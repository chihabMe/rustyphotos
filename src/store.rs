//! Settings, the photo index and where the thumbnail cache lives.
//! None of this is ever written into the user's photo folders.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::library::Library;
use crate::meta::{Photo, SortBy};

const INDEX_VERSION: u32 = 4;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub folders: Vec<PathBuf>,
    pub sort: SortBy,
    pub row_height: f32,
    pub slideshow_seconds: f32,
    pub theme: Theme,
    pub sidebar: bool,
    /// Show camera details next to an opened photo.
    pub info: bool,
    pub muted: bool,
    pub pen: Pen,
    /// The user has asked for people to be found.
    pub people: bool,
}

/// How the user drew last time.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pen {
    pub color: [u8; 3],
    pub size: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            // Works on first start without any setup.
            folders: dirs::picture_dir()
                .into_iter()
                .filter(|p| p.is_dir())
                .collect(),
            sort: SortBy::Taken,
            row_height: 180.0,
            slideshow_seconds: 4.0,
            theme: Theme::System,
            sidebar: true,
            info: false,
            muted: false,
            pen: Pen {
                color: [255, 59, 48],
                size: 0.3,
            },
            people: false,
        }
    }
}

#[derive(Clone)]
pub struct Store {
    config: PathBuf,
    cache: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct Index {
    version: u32,
    photos: Vec<Photo>,
}

/// The folder Windows gives to an app from the Microsoft Store. Files such an app writes elsewhere in AppData
/// are hidden from other programs, and printing or setting a background needs them to be seen.
#[cfg(windows)]
fn own_folder() -> Option<PathBuf> {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFamilyName;
    let mut name = [0u16; 256];
    let mut len = name.len() as u32;
    // SAFETY: `len` is the size of `name`.
    let r = unsafe {
        GetCurrentPackageFamilyName(&mut len, Some(windows::core::PWSTR(name.as_mut_ptr())))
    };
    if r != ERROR_SUCCESS {
        return None;
    }
    let name = String::from_utf16_lossy(&name[..(len as usize).saturating_sub(1)]);
    Some(dirs::data_local_dir()?.join("Packages").join(name))
}

impl Store {
    pub fn system() -> Store {
        #[cfg(windows)]
        if let Some(own) = own_folder() {
            return Store {
                config: own.join("LocalState"),
                cache: own.join("LocalCache"),
            };
        }
        let temp = std::env::temp_dir;
        Store {
            config: dirs::config_dir().unwrap_or_else(temp).join("rustyphotos"),
            cache: dirs::cache_dir().unwrap_or_else(temp).join("rustyphotos"),
        }
    }

    /// Keep everything in one folder. For portable use and for tests.
    pub fn at(dir: &Path) -> Store {
        Store {
            config: dir.join("config"),
            cache: dir.join("cache"),
        }
    }

    pub fn thumbs(&self) -> PathBuf {
        self.cache.join("thumbs")
    }

    pub fn settings(&self) -> Settings {
        fs::read(self.config.join("settings.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save_settings(&self, s: &Settings) -> io::Result<()> {
        write_whole(
            &self.config.join("settings.json"),
            &serde_json::to_vec_pretty(s)?,
        )
    }

    /// Favourites, albums and names of people.
    pub fn library(&self) -> Library {
        fs::read(self.config.join("library.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save_library(&self, l: &Library) -> io::Result<()> {
        write_whole(
            &self.config.join("library.json"),
            &serde_json::to_vec_pretty(&l.writable())?,
        )
    }

    pub fn faces(&self) -> PathBuf {
        self.cache.join("faces.bin")
    }

    /// For things other programs need to read, such as the desktop background.
    pub fn shared(&self) -> PathBuf {
        self.cache.join("shared")
    }

    pub fn index(&self) -> Vec<Photo> {
        fs::read(self.cache.join("index.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Index>(&b).ok())
            .filter(|i| i.version == INDEX_VERSION)
            .map(|i| i.photos)
            .unwrap_or_default()
    }

    pub fn save_index(&self, photos: &[Photo]) -> io::Result<()> {
        // JSON cannot hold file names that are not valid Unicode. Those few are re-read.
        let photos = photos
            .iter()
            .filter(|p| p.path.to_str().is_some())
            .cloned()
            .collect();
        let b = serde_json::to_vec(&Index {
            version: INDEX_VERSION,
            photos,
        })?;
        write_whole(&self.cache.join("index.json"), &b)
    }
}

/// Write to a temporary file and rename, so a crash never leaves half a file behind.
pub fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(d) = path.parent() {
        fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension(format!("tmp{:?}", std::thread::current().id()));
    fs::File::create(&tmp)?.write_all(bytes)?;
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}
