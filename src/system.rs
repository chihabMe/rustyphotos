//! What the rest of the computer does for the app: clipboard, folders, other programs,
//! the desktop background, printing, sharing and reading text.
//!
//! Most of it can take a moment, so call it from another thread where noted.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::pixels::Pixels;

/// The Linux clipboard only lasts as long as the program that filled it keeps it open.
static CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);

fn clipboard(
    f: impl FnOnce(&mut arboard::Clipboard) -> Result<(), arboard::Error>,
) -> Result<(), String> {
    let mut c = CLIPBOARD.lock().unwrap();
    if c.is_none() {
        *c = Some(arboard::Clipboard::new().map_err(|e| e.to_string())?);
    }
    f(c.as_mut().unwrap()).map_err(|e| e.to_string())
}

pub fn copy_picture(p: &Pixels) -> Result<(), String> {
    clipboard(|c| {
        c.set_image(arboard::ImageData {
            width: p.w as usize,
            height: p.h as usize,
            bytes: (&p.data[..]).into(),
        })
    })
}

/// Files that can be pasted into a folder or a message.
pub fn copy_files(files: &[PathBuf]) -> Result<(), String> {
    clipboard(|c| c.set().file_list(files))
}

pub fn copy_text(t: &str) -> Result<(), String> {
    clipboard(|c| c.set_text(t))
}

/// A program that can open a photo.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub name: String,
    command: Vec<String>,
}

/// A word in a photo. Places are parts of the width and height, from 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub line: u32,
}

/// The words of a photo as text, one line after the other.
pub fn text(words: &[Word]) -> String {
    let mut out = String::new();
    for (i, w) in words.iter().enumerate() {
        if i > 0 {
            out.push(if words[i - 1].line == w.line {
                ' '
            } else {
                '\n'
            });
        }
        out.push_str(&w.text);
    }
    out
}

pub use imp::*;

#[cfg(not(windows))]
mod imp {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};

    pub const CAN_SHARE: bool = false;
    pub const CAN_LOCK: bool = false;
    /// Windows has its own window to choose a program.
    pub const OWN_CHOOSER: bool = false;

    fn run(program: &str, args: &[&str]) -> bool {
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    fn address(path: &Path) -> String {
        use std::fmt::Write;
        let mut s = String::from("file://");
        for b in path.as_os_str().as_encoded_bytes() {
            if b.is_ascii_alphanumeric() || b"/-_.~".contains(b) {
                s.push(*b as char);
            } else {
                let _ = write!(s, "%{b:02X}");
            }
        }
        s
    }

    /// Not on the main thread.
    pub fn show_in_folder(path: &Path) -> Result<(), String> {
        let items = format!("array:string:{}", address(path));
        let shown = run(
            "dbus-send",
            &[
                "--session",
                "--print-reply",
                "--reply-timeout=2500",
                "--dest=org.freedesktop.FileManager1",
                "/org/freedesktop/FileManager1",
                "org.freedesktop.FileManager1.ShowItems",
                &items,
                "string:",
            ],
        );
        if shown {
            return Ok(());
        }
        open::that_detached(path.parent().unwrap_or(path)).map_err(|e| e.to_string())
    }

    fn mime(path: &Path) -> &'static str {
        let e = path.extension().unwrap_or_default().to_string_lossy();
        match e.to_lowercase().as_str() {
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "webp" => "image/webp",
            "bmp" => "image/bmp",
            "tif" | "tiff" => "image/tiff",
            "heic" | "heif" => "image/heif",
            "svg" => "image/svg+xml",
            "mp4" | "m4v" => "video/mp4",
            "mov" => "video/quicktime",
            "mkv" => "video/x-matroska",
            "webm" => "video/webm",
            "avi" => "video/x-msvideo",
            _ => "image/png",
        }
    }

    /// The command of a desktop entry, without the places for file names.
    fn words(exec: &str) -> Vec<String> {
        let (mut out, mut word, mut quoted, mut any) = (vec![], String::new(), false, false);
        let mut chars = exec.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => (quoted, any) = (!quoted, true),
                '\\' if quoted => word.extend(chars.next()),
                '%' => {
                    if chars.next() == Some('%') {
                        word.push('%');
                    }
                }
                ' ' if !quoted => {
                    if any || !word.is_empty() {
                        out.push(std::mem::take(&mut word));
                    }
                    any = false;
                }
                c => word.push(c),
            }
        }
        if any || !word.is_empty() {
            out.push(word);
        }
        out
    }

    pub(super) fn entry(text: &str, mime: &str) -> Option<Program> {
        let main = text.split("\n[").next()?;
        let get = |key: &str| {
            main.lines()
                .find_map(|l| l.strip_prefix(key)?.trim_start().strip_prefix('='))
                .map(str::trim)
        };
        if get("NoDisplay") == Some("true")
            || get("Hidden") == Some("true")
            || get("Terminal") == Some("true")
            || !get("MimeType")?.split(';').any(|m| m == mime)
        {
            return None;
        }
        let command = words(get("Exec")?);
        (!command.is_empty()).then(|| Program {
            name: get("Name").unwrap_or("?").to_owned(),
            command,
        })
    }

    /// Programs that say they can open this kind of file.
    pub fn programs(path: &Path) -> Vec<Program> {
        let mime = mime(path);
        let mut dirs: Vec<PathBuf> = dirs::data_dir().into_iter().collect();
        let system = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
        dirs.extend(
            system
                .split(':')
                .filter(|d| !d.is_empty())
                .map(PathBuf::from),
        );
        dirs.extend(["/usr/local/share".into(), "/usr/share".into()]);
        let mut all: Vec<Program> = dirs
            .iter()
            .filter_map(|d| std::fs::read_dir(d.join("applications")).ok())
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|e| e == "desktop"))
            .filter_map(|e| entry(&std::fs::read_to_string(e.path()).ok()?, mime))
            .filter(|p| p.name != "RustyPhotos")
            .collect();
        all.sort_by_key(|p| p.name.to_lowercase());
        all.dedup_by(|a, b| a.name == b.name);
        all
    }

    pub fn open_with(p: &Program, path: &Path) -> Result<(), String> {
        let mut c = Command::new(&p.command[0]);
        let mut child = c
            .args(&p.command[1..])
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("{} did not start: {e}", p.name))?;
        std::thread::spawn(move || child.wait());
        Ok(())
    }

    pub fn choose_program(_: &Path) -> Result<(), String> {
        Err("not on this system".into())
    }

    /// Not on the main thread.
    pub fn set_background(path: &Path) -> Result<(), String> {
        let (file, uri) = (path.to_string_lossy(), address(path));
        let desktop = std::env::var("XDG_CURRENT_DESKTOP")
            .unwrap_or_default()
            .to_lowercase();
        let gnome = || {
            let key = "org.gnome.desktop.background";
            let dark = run("gsettings", &["set", key, "picture-uri-dark", &uri]);
            run("gsettings", &["set", key, "picture-uri", &uri]) || dark
        };
        let done = if ["gnome", "unity", "pantheon", "budgie"]
            .iter()
            .any(|d| desktop.contains(d))
        {
            gnome()
        } else if desktop.contains("kde") {
            run("plasma-apply-wallpaperimage", &[&file])
        } else if desktop.contains("cinnamon") {
            let key = "org.cinnamon.desktop.background";
            run("gsettings", &["set", key, "picture-uri", &uri])
        } else if desktop.contains("mate") {
            let key = "org.mate.background";
            run("gsettings", &["set", key, "picture-filename", &file])
        } else {
            // Small desktops: whichever wallpaper program is running answers.
            run("noctalia", &["msg", "wallpaper-set", &file])
                || run("awww", &["img", &file])
                || run("swww", &["img", &file])
                || run("hyprctl", &["hyprpaper", "reload", &format!(",{file}")])
                || run("feh", &["--no-fehbg", "--bg-fill", &file])
        };
        if done {
            Ok(())
        } else {
            Err("this desktop does not let other programs change it".into())
        }
    }

    pub fn set_lock_screen(_: &Path) -> Result<(), String> {
        Err("not on this system".into())
    }

    /// Prints on the usual printer. Not on the main thread.
    pub fn print(path: &Path) -> Result<(), String> {
        let out = Command::new("lp")
            .args(["-o", "fit-to-page", "--"])
            .arg(path)
            .output()
            .map_err(|_| "no printing system was found".to_owned())?;
        if out.status.success() {
            return Ok(());
        }
        let e = String::from_utf8_lossy(&out.stderr);
        let e = e.lines().next().unwrap_or("it did not work");
        Err(e.trim_start_matches("lp: ").to_owned())
    }

    pub fn share(_: &[PathBuf]) -> Result<(), String> {
        Err("not on this system".into())
    }

    /// Finds the words in a photo with the program tesseract. Not on the main thread.
    pub fn read_text(p: &Pixels) -> Result<Vec<Word>, String> {
        let mut child = Command::new("tesseract")
            .args(["-", "-", "--psm", "11", "tsv"])
            .env("OMP_THREAD_LIMIT", "4")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "tesseract is needed to read text".to_owned())?;
        let mut file = format!("P6 {} {} 255\n", p.w, p.h).into_bytes();
        file.extend(p.data.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]));
        let mut input = child.stdin.take().ok_or("tesseract does not listen")?;
        let writer = std::thread::spawn(move || input.write_all(&file));
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        let _ = writer.join();
        Ok(table(&String::from_utf8_lossy(&out.stdout), p.w, p.h))
    }

    pub(super) fn table(tsv: &str, w: u32, h: u32) -> Vec<Word> {
        let (mut words, mut last, mut line) = (Vec::new(), None, 0);
        for l in tsv.lines().skip(1) {
            let c: Vec<&str> = l.splitn(12, '\t').collect();
            if c.len() < 12 || c[0] != "5" {
                continue;
            }
            let n = |i: usize| c[i].parse::<f32>().unwrap_or(0.0);
            let text = c[11].trim();
            // Guesses, and marks that are only dirt.
            if n(10) < 45.0 || !text.chars().any(char::is_alphanumeric) {
                continue;
            }
            let place = (c[2].to_owned(), c[3].to_owned(), c[4].to_owned());
            if last.as_ref().is_some_and(|l| *l != place) {
                line += 1;
            }
            last = Some(place);
            words.push(Word {
                text: text.to_owned(),
                x: n(6) / w as f32,
                y: n(7) / h as f32,
                w: n(8) / w as f32,
                h: n(9) / h as f32,
                line,
            });
        }
        words
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::ApplicationModel::DataTransfer::{DataRequestedEventArgs, DataTransferManager};
    use windows::Foundation::TypedEventHandler;
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    use windows::Storage::{IStorageItem, StorageFile};
    use windows::System::UserProfile::LockScreen;
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::Win32::UI::Shell::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{AgileReference, HSTRING, Interface, PCWSTR, w};

    pub const CAN_SHARE: bool = true;
    pub const CAN_LOCK: bool = true;
    pub const OWN_CHOOSER: bool = true;

    fn said(e: windows::core::Error) -> String {
        e.message()
    }

    fn file(path: &Path) -> windows::core::Result<StorageFile> {
        StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()
    }

    pub fn show_in_folder(path: &Path) -> Result<(), String> {
        use std::os::windows::process::CommandExt;
        // Explorer reads the quotes itself. A path cannot contain one.
        std::process::Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{}\"", path.display()))
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub fn programs(_: &Path) -> Vec<Program> {
        Vec::new()
    }

    pub fn open_with(p: &Program, path: &Path) -> Result<(), String> {
        std::process::Command::new(&p.command[0])
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub fn choose_program(path: &Path) -> Result<(), String> {
        let path = HSTRING::from(path.as_os_str());
        let info = OPENASINFO {
            pcszFile: PCWSTR(path.as_ptr()),
            pcszClass: PCWSTR::null(),
            oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_EXEC,
        };
        // SAFETY: `path` outlives the call.
        match unsafe { SHOpenWithDialog(Some(GetForegroundWindow()), &info) } {
            // Closed without choosing.
            Err(e) if e.code().0 as u32 == 0x8007_04C7 => Ok(()),
            r => r.map_err(said),
        }
    }

    /// Not on the main thread.
    pub fn set_background(path: &Path) -> Result<(), String> {
        let path = HSTRING::from(path.as_os_str());
        // SAFETY: plain calls; COM stays ready on this thread until it ends.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            // The Windows desktop does it itself. A setting written by an app from the Store would be private to
            // that app, and gone after a restart.
            let desktop: IDesktopWallpaper =
                CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL).map_err(said)?;
            desktop
                .SetWallpaper(PCWSTR::null(), PCWSTR(path.as_ptr()))
                .map_err(said)
        }
    }

    pub fn set_lock_screen(path: &Path) -> Result<(), String> {
        file(path)
            .and_then(|f| LockScreen::SetImageFileAsync(&f)?.join())
            .map_err(said)
    }

    /// Opens the print window of Windows, with printer, paper size and borders.
    pub fn print(path: &Path) -> Result<(), String> {
        let path = HSTRING::from(path.as_os_str());
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            // The entry in the right-click menu of photos, whichever app opens them.
            fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
            lpVerb: w!("print"),
            lpFile: PCWSTR(path.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // SAFETY: `info` is complete and `path` outlives the call.
        unsafe { ShellExecuteExW(&mut info) }.map_err(said)
    }

    /// Opens the share window of Windows. On the main thread.
    pub fn share(files: &[PathBuf]) -> Result<(), String> {
        let files = files.to_vec();
        // The files are looked up elsewhere: the main thread must not wait for itself.
        let items = std::thread::spawn(move || -> windows::core::Result<Vec<_>> {
            files
                .iter()
                .map(|p| AgileReference::new(&file(p)?.cast::<IStorageItem>()?))
                .collect()
        })
        .join()
        .map_err(|_| "the files could not be read".to_owned())?
        .map_err(said)?;
        let go = || -> windows::core::Result<()> {
            let share: IDataTransferManagerInterop =
                windows::core::factory::<DataTransferManager, IDataTransferManagerInterop>()?;
            // SAFETY: plain calls with this app's own window.
            unsafe {
                let window = GetForegroundWindow();
                let manager: DataTransferManager = share.GetForWindow(window)?;
                let title = HSTRING::from(match items.len() {
                    1 => "Photo".to_owned(),
                    n => format!("{n} photos"),
                });
                manager.DataRequested(&TypedEventHandler::new(
                    move |_, a: windows::core::Ref<DataRequestedEventArgs>| {
                        let data = a.ok()?.Request()?.Data()?;
                        data.Properties()?.SetTitle(&title)?;
                        let items: windows::core::Result<Vec<Option<IStorageItem>>> =
                            items.iter().map(|f| f.resolve().map(Some)).collect();
                        let items = windows_collections::IIterable::from_marshaled(items?)?;
                        data.SetStorageItemsReadOnly(&items)
                    },
                ))?;
                share.ShowShareUIForWindow(window)
            }
        };
        go().map_err(said)
    }

    /// Finds the words in a photo with the text reader of Windows. Not on the main thread.
    pub fn read_text(p: &Pixels) -> Result<Vec<Word>, String> {
        let go = || -> windows::core::Result<Vec<Word>> {
            let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
            let max = OcrEngine::MaxImageDimension()?;
            let long = p.w.max(p.h);
            let small = (long > max)
                .then(|| crate::pixels::resized(p, p.w * max / long, p.h * max / long))
                .flatten();
            let p = small.as_ref().unwrap_or(p);
            let mut data = p.data.clone();
            data.chunks_exact_mut(4).for_each(|c| c.swap(0, 2));
            let writer = DataWriter::new()?;
            writer.WriteBytes(&data)?;
            let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
                &writer.DetachBuffer()?,
                BitmapPixelFormat::Bgra8,
                p.w as i32,
                p.h as i32,
            )?;
            let found = engine.RecognizeAsync(&bitmap)?.join()?;
            let mut out = Vec::new();
            for (n, line) in found.Lines()?.into_iter().enumerate() {
                for word in line.Words()? {
                    let r = word.BoundingRect()?;
                    out.push(Word {
                        text: word.Text()?.to_string_lossy(),
                        x: r.X / p.w as f32,
                        y: r.Y / p.h as f32,
                        w: r.Width / p.w as f32,
                        h: r.Height / p.h as f32,
                        line: n as u32,
                    });
                }
            }
            Ok(out)
        };
        go().map_err(|e| {
            let m = e.message();
            if m.is_empty() {
                "Windows has no text reader for your language".into()
            } else {
                m
            }
        })
    }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    #[test]
    fn desktop_entries() {
        let e = "[Desktop Entry]\nName=My Viewer\nExec=\"/opt/my app/view\" --new %U\n\
                 MimeType=image/png;image/jpeg;\n\n[Desktop Action x]\nName=Other\nExec=no\n";
        let p = imp::entry(e, "image/jpeg").unwrap();
        assert_eq!(p.name, "My Viewer");
        assert_eq!(p.command, ["/opt/my app/view", "--new"]);
        assert!(imp::entry(e, "image/gif").is_none());
        assert!(imp::entry(&e.replace("\n\n", "\nNoDisplay=true\n\n"), "image/png").is_none());
    }

    #[test]
    fn words_and_lines() {
        let row = |line: u32, sure: u32, t: &str| {
            format!("5\t1\t1\t1\t{line}\t1\t10\t20\t30\t40\t{sure}\t{t}")
        };
        let t = [
            "level".into(),
            row(1, 96, "Hello"),
            row(1, 90, "there"),
            row(1, 12, "guess"),
            row(2, 88, "again"),
            row(3, 88, "|"),
        ]
        .join("\n");
        let w = imp::table(&t, 100, 200);
        assert_eq!(text(&w), "Hello there\nagain");
        assert_eq!((w[0].x, w[0].y, w[0].w, w[0].h), (0.1, 0.1, 0.3, 0.2));
    }
}
