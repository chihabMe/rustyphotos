//! Settings, the photo index and where the thumbnail cache lives.
//! Nothing is ever written into the user's photo folders.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::meta::{Photo, SortBy};

const INDEX_VERSION: u32 = 3;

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

impl Store {
    pub fn system() -> Store {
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
