# RustyPhotos

All your photos on this computer, by date. No cloud, no account, no OneDrive.

> Early version. It works, but there is no installer yet.

## What it does

- Shows every photo in your folders on one page, grouped by month
- Year bar on the right: drag it to jump through the years
- Click a photo to open it, scroll to zoom, drag to move
- Slideshow
- Sort by date taken or date modified
- Moves photos to the Recycle Bin / Trash, and only after asking
- Skips damaged files instead of crashing

RustyPhotos never changes your photo files, and it has no code that connects to the internet.

Opens JPEG, PNG, WebP, GIF (first frame), BMP, TIFF and ICO.

## Keys

| Gallery | |
|---|---|
| Arrows or `h` `j` `k` `l` | Move |
| `Enter` or `Space` | Open photo |
| `gg` / `G` | Newest / oldest |
| `+` / `-` | Bigger / smaller photos |
| `S` | Slideshow |
| `Delete` | Move to the Recycle Bin / Trash |
| `F5` / `F11` | Look for new photos / full screen |

| Photo | |
|---|---|
| Left / right or `h` `l` | Previous / next |
| `+` `-` `0` `1` | Zoom in, out, fit, actual size |
| `R` / `Shift+R` | Rotate the view |
| `F` | Full screen |
| `Esc` or `Q` | Back |

## Build it

Install [Rust](https://rustup.rs), then:

```
cargo build --release
```

The program is `target/release/rustyphotos` (`rustyphotos.exe` on Windows).

```
rustyphotos                 open your library
rustyphotos FOLDER          show one folder, without adding it
rustyphotos PHOTO           open a photo and its folder
rustyphotos --data FOLDER   keep settings and previews in FOLDER (portable)
```

## Not there yet

HEIC (iPhone photos), videos, importing from a phone or SD card, and a Windows installer.

## License

MIT. Not affiliated with Microsoft.
