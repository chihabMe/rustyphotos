//! Who is in the photos. Faces are looked for only after the user has asked for it,
//! one photo after another in the background, and the answers stay on this computer.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

use crate::decode;
use crate::library::Person;
use crate::meta::Photo;
use crate::smart;

#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    /// Left, top, width and height, from 0 to 1.
    pub at: [f32; 4],
    pub who: Vec<i8>,
}

pub type Faces = HashMap<u128, Vec<Face>>;

const LENGTH: usize = 128;
const MAGIC: &[u8] = b"RPF1";

fn small(v: &[f32]) -> Vec<i8> {
    // Values of a vector of length 1 with 128 parts are rarely larger than 0.4.
    v.iter()
        .map(|v| (v * 300.0).clamp(-127.0, 127.0).round() as i8)
        .collect()
}

/// Similarity from -1 to 1.
pub fn alike(a: &[i8], b: &[i8]) -> f32 {
    let (mut ab, mut aa, mut bb) = (0i32, 0i32, 0i32);
    for (a, b) in a.iter().zip(b) {
        let (a, b) = (i32::from(*a), i32::from(*b));
        ab += a * b;
        aa += a * a;
        bb += b * b;
    }
    ab as f32 / ((aa as f32) * (bb as f32)).sqrt().max(1.0)
}

pub fn load(path: &Path) -> Faces {
    let mut out = Faces::new();
    let Ok(file) = std::fs::read(path) else {
        return out;
    };
    let Some(mut b) = file.strip_prefix(MAGIC) else {
        return out;
    };
    while b.len() >= 17 {
        let key = u128::from_le_bytes(b[..16].try_into().unwrap());
        let n = b[16] as usize;
        b = &b[17..];
        if b.len() < n * (16 + LENGTH) {
            break;
        }
        let faces = b[..n * (16 + LENGTH)]
            .chunks_exact(16 + LENGTH)
            .map(|c| Face {
                at: std::array::from_fn(|i| {
                    f32::from_le_bytes(c[i * 4..][..4].try_into().unwrap())
                }),
                who: c[16..].iter().map(|v| *v as i8).collect(),
            })
            .collect();
        out.insert(key, faces);
        b = &b[n * (16 + LENGTH)..];
    }
    out
}

pub fn save(path: &Path, faces: &Faces) -> std::io::Result<()> {
    let mut b = MAGIC.to_vec();
    for (key, list) in faces {
        b.extend(key.to_le_bytes());
        let list = &list[..list.len().min(255)];
        b.push(list.len() as u8);
        for f in list {
            f.at.iter().for_each(|v| b.extend(v.to_le_bytes()));
            b.extend(f.who.iter().map(|v| *v as u8));
        }
    }
    crate::store::write_whole(path, &b)
}

/// Looks through photos on a few threads.
pub struct Search {
    pub done: Arc<AtomicUsize>,
    pub all: usize,
    stop: Arc<AtomicBool>,
    found: Receiver<(u128, Vec<Face>)>,
}

impl Search {
    pub fn start(
        photos: Vec<Photo>,
        threads: usize,
        wake: impl Fn() + Send + Clone + 'static,
    ) -> Search {
        let all = photos.len();
        let (done, stop) = (
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicBool::new(false)),
        );
        let list = Arc::new(Mutex::new(photos));
        let (tx, found) = channel();
        for _ in 0..threads {
            let (list, tx, done, stop, wake) = (
                list.clone(),
                tx.clone(),
                done.clone(),
                stop.clone(),
                wake.clone(),
            );
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let Some(p) = list.lock().unwrap().pop() else {
                        break;
                    };
                    let faces = look(&p.path, p.orientation);
                    let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                    if tx.send((p.key(), faces)).is_err() {
                        return;
                    }
                    if n.is_multiple_of(8) || n == all {
                        wake();
                    }
                }
            });
        }
        Search {
            done,
            all,
            stop,
            found,
        }
    }

    /// Add what has been found. True when that was the last of it.
    pub fn receive(&self, faces: &mut Faces) -> bool {
        // Read before the answers, so that none can be missed.
        let last = self.done.load(Ordering::Relaxed) >= self.all;
        faces.extend(self.found.try_iter());
        last
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub fn look(path: &Path, orientation: u8) -> Vec<Face> {
    let Ok(p) = decode::load(path, orientation, 1280, 1280) else {
        return Vec::new();
    };
    std::panic::catch_unwind(|| smart::faces(&p).unwrap_or_default())
        .unwrap_or_default()
        .into_iter()
        .map(|f| Face {
            at: [f.x, f.y, f.w, f.h],
            who: small(&f.who),
        })
        .collect()
}

/// All faces that seem to belong to one person.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub name: Option<String>,
    /// Photo and number of the face in it. The first one is the clearest.
    pub faces: Vec<(u128, usize)>,
    pub center: Vec<i8>,
}

/// The authors of the network suggest 0.363 for two single faces. Comparing with an
/// average is more reliable, and mixing two people up is worse than splitting one.
const SAME: f32 = 0.44;

pub fn group(faces: &Faces, known: &[Person]) -> Vec<Group> {
    struct Sum {
        name: Option<String>,
        sum: Vec<i32>,
        mean: Vec<i8>,
        faces: Vec<(u128, usize)>,
    }
    fn mean(sum: &[i32]) -> Vec<i8> {
        let top = sum.iter().map(|v| v.abs()).max().unwrap_or(1).max(1);
        sum.iter().map(|v| (v * 127 / top) as i8).collect()
    }
    let mut groups: Vec<Sum> = known
        .iter()
        .filter(|p| p.face.len() == LENGTH)
        .map(|p| Sum {
            name: Some(p.name.clone()),
            // A name given by hand weighs more than a single face.
            sum: p.face.iter().map(|v| i32::from(*v) * 4).collect(),
            mean: p.face.clone(),
            faces: Vec::new(),
        })
        .collect();
    // Large faces first: they are the clearest and make the best start.
    let mut all: Vec<(u128, usize, &Face)> = faces
        .iter()
        .flat_map(|(k, l)| l.iter().enumerate().map(|(i, f)| (*k, i, f)))
        .collect();
    let size = |f: &Face| f.at[2] * f.at[3];
    all.sort_by(|a, b| size(b.2).total_cmp(&size(a.2)).then(a.0.cmp(&b.0)));
    for (key, i, f) in all {
        let best = groups
            .iter()
            .enumerate()
            // One person is not twice in the same photo.
            .filter(|(_, g)| !g.faces.iter().any(|x| x.0 == key))
            .map(|(j, g)| (alike(&g.mean, &f.who), j))
            .max_by(|a, b| a.0.total_cmp(&b.0));
        match best {
            Some((v, j)) if v > SAME => {
                let g = &mut groups[j];
                g.sum
                    .iter_mut()
                    .zip(&f.who)
                    .for_each(|(s, v)| *s += i32::from(*v));
                g.mean = mean(&g.sum);
                g.faces.push((key, i));
            }
            _ => groups.push(Sum {
                name: None,
                sum: f.who.iter().map(|v| i32::from(*v)).collect(),
                mean: f.who.clone(),
                faces: vec![(key, i)],
            }),
        }
    }
    // Groups that have grown towards each other are one person after all.
    groups.sort_by_key(|g| (g.name.is_none(), std::cmp::Reverse(g.faces.len())));
    let mut out: Vec<Sum> = Vec::new();
    for g in groups {
        let same = out.iter_mut().find(|o| {
            (g.name.is_none() || g.name == o.name) && alike(&o.mean, &g.mean) > SAME + 0.1
        });
        match same {
            Some(o) => {
                o.sum.iter_mut().zip(&g.sum).for_each(|(a, b)| *a += b);
                o.mean = mean(&o.sum);
                o.faces.extend(g.faces);
            }
            None => out.push(g),
        }
    }
    let mut out: Vec<Group> = out
        .into_iter()
        // Someone seen once or twice was probably only passing by.
        .filter(|g| g.faces.len() >= if g.name.is_some() { 1 } else { 3 })
        .map(|g| Group {
            name: g.name,
            faces: g.faces,
            center: g.mean,
        })
        .collect();
    out.sort_by_key(|g| (g.name.is_none(), std::cmp::Reverse(g.faces.len())));
    out
}

/// Photos that still have to be looked at.
pub fn missing(photos: &[Photo], faces: &Faces) -> Vec<Photo> {
    let mut v: Vec<Photo> = photos
        .iter()
        .filter(|p| !p.is_video() && p.readable() && !faces.contains_key(&p.key()))
        .cloned()
        .collect();
    // The list is worked off from the end: newest photos first.
    v.sort_by_key(|p| p.taken.unwrap_or(p.modified));
    v
}

pub fn file_of(photos: &[Photo], key: u128) -> Option<PathBuf> {
    photos
        .iter()
        .find(|p| p.key() == key)
        .map(|p| p.path.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(person: usize, noise: usize, size: f32) -> Face {
        let mut v = vec![0.02; LENGTH];
        (0..12).for_each(|i| v[person * 12 + i] = 0.28);
        v[60 + noise % 60] += 0.12;
        Face {
            at: [0.1, 0.1, size, size],
            who: small(&v),
        }
    }

    #[test]
    fn groups_people_and_keeps_names() {
        let mut faces = Faces::new();
        for i in 0..10u128 {
            faces.insert(
                i,
                vec![face(0, i as usize, 0.2), face(1, i as usize + 7, 0.1)],
            );
        }
        faces.insert(50, vec![face(2, 3, 0.4)]);
        let g = group(&faces, &[]);
        assert_eq!(g.len(), 2, "one that was seen once is not shown");
        assert!(g.iter().all(|g| g.faces.len() == 10 && g.name.is_none()));
        let who = g.iter().find(|g| g.faces[0].1 == 1).unwrap();
        let known = [Person {
            name: "Sara".into(),
            face: who.center.clone(),
        }];
        let g = group(&faces, &known);
        assert_eq!(g[0].name.as_deref(), Some("Sara"));
        assert!(g[0].faces.iter().all(|f| f.1 == 1) && g[0].faces.len() == 10);
    }

    #[test]
    fn faces_survive_saving() {
        let dir = std::env::temp_dir().join(format!("rp-faces-{}", std::process::id()));
        let file = dir.join("faces.bin");
        let faces = Faces::from([(7, vec![face(1, 2, 0.3), face(0, 9, 0.2)]), (9, vec![])]);
        save(&file, &faces).unwrap();
        assert_eq!(load(&file), faces);
        std::fs::write(&file, b"RPF1 broken").unwrap();
        assert!(load(&file).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
