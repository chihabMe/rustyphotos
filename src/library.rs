//! What the user says about photos: favourites, albums, and who is who.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub favorites: BTreeSet<PathBuf>,
    pub albums: Vec<Album>,
    pub people: Vec<Person>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Album {
    pub name: String,
    pub photos: BTreeSet<PathBuf>,
}

/// A name and what the face looks like.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Person {
    pub name: String,
    pub face: Vec<i8>,
}

impl Library {
    /// All of them become favourites, or none if they all are.
    pub fn toggle(&mut self, photos: &[PathBuf]) -> bool {
        let on = !photos.iter().all(|p| self.favorites.contains(p));
        for p in photos {
            if on {
                self.favorites.insert(p.clone());
            } else {
                self.favorites.remove(p);
            }
        }
        on
    }

    /// The file has a new name.
    pub fn renamed(&mut self, from: &Path, to: &Path) {
        for set in self.sets() {
            if set.remove(from) {
                set.insert(to.to_owned());
            }
        }
    }

    pub fn deleted(&mut self, path: &Path) {
        for set in self.sets() {
            set.remove(path);
        }
    }

    fn sets(&mut self) -> impl Iterator<Item = &mut BTreeSet<PathBuf>> {
        std::iter::once(&mut self.favorites).chain(self.albums.iter_mut().map(|a| &mut a.photos))
    }

    /// JSON cannot hold the few file names that are not valid Unicode.
    pub(crate) fn writable(&self) -> Library {
        let mut l = self.clone();
        for set in l.sets() {
            set.retain(|p| p.to_str().is_some());
        }
        l
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_files() {
        let (a, b, c) = (PathBuf::from("a"), PathBuf::from("b"), PathBuf::from("c"));
        let mut l = Library::default();
        assert!(l.toggle(std::slice::from_ref(&a)));
        assert!(l.toggle(&[a.clone(), b.clone()]));
        assert_eq!(l.favorites.len(), 2);
        assert!(!l.toggle(&[a.clone(), b.clone()]));
        l.toggle(&[a.clone(), b.clone()]);
        l.albums.push(Album {
            name: "Trip".into(),
            photos: [a.clone()].into(),
        });
        l.renamed(&a, &c);
        assert!(l.favorites.contains(&c) && l.albums[0].photos.contains(&c));
        l.deleted(&c);
        assert!(l.favorites.len() == 1 && l.albums[0].photos.is_empty());
    }
}
