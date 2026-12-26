<img src="assets/icon.png" width="72" align="left" alt="">

# RustyPhotos

All your photos on this computer, by date. No cloud, no account, no OneDrive.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="assets/gallery-light.jpg">
  <img src="assets/gallery-dark.jpg" alt="The gallery: photos grouped by month, folders on the left">
</picture>

![One photo, with a filmstrip below and a soft glow of its colours around it](assets/photo.jpg)

> Early version for Windows 10 and 11 and Linux. Please [report](https://github.com/chihabMe/rustyphotos/issues) what breaks on your computer.

## What it does

- Shows every photo and video in your folders on one page, grouped by month
- Years on the right edge: drag there to jump through time
- Light and dark, like your system or as you choose
- Camera, lens, exposure and size of every photo, one key away
- Opens iPhone photos (HEIC) without buying or installing anything
- Imports new photos from a memory card or phone folder, sorted by month. It skips what you already have and never deletes anything from the card
- Zoom, rotate the view, slideshow
- Sorts by date taken or date changed
- Moves photos to the Recycle Bin / Trash, and only after asking
- Skips damaged files instead of crashing

RustyPhotos never changes your photo files, and it has no code that connects to the internet.

Opens JPEG, HEIC, PNG, WebP, GIF (first frame), BMP, TIFF and ICO. Videos appear in the gallery and
play in your usual video player.

## Keys

| Gallery | |
|---|---|
| Arrows or `h` `j` `k` `l` | Move |
| `Enter` or `Space` | Open photo |
| `gg` / `G` | Newest / oldest |
| `+` / `-` or `Ctrl` + wheel | Larger / smaller photos |
| `B` | Show or hide the folders |
| `S` | Slideshow |
| `Delete` | Move to the Recycle Bin / Trash |
| `F5` / `F11` | Look for new photos / full screen |

| Photo | |
|---|---|
| Left / right or `h` `l` | Previous / next |
| `+` `-` `0` `1` | Zoom in, out, fit, actual size |
| `R` / `Shift+R` | Rotate the view |
| `I` | Details |
| `F` | Full screen |
| `Enter` | Play a video |
| `Esc` or `Q` | Back |

## Get it

The [releases page](https://github.com/chihabMe/rustyphotos/releases) has a Windows installer, a single
`rustyphotos.exe` that runs without installing, and a Linux build. Windows may warn that the publisher is
unknown, because the program is not signed yet.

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

- Raw photos (they are imported, but not shown)
- Phones connected by cable that do not appear as a drive or folder
- Videos show a picture on Linux only when `ffmpeg` is installed
- Search, albums and editing

## License

MIT. Not affiliated with Microsoft.

The program contains the [Inter](https://rsms.me/inter/) font (SIL Open Font License) and icons from
[Lucide](https://lucide.dev) (ISC). `rustyphotos --licenses` prints the full texts. The photos in the
pictures above are from [Unsplash](https://unsplash.com).
