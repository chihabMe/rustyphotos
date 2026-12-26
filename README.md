<img src="assets/icon.png" width="72" align="left" alt="">

# RustyPhotos

A fast photo app for Windows and Linux. Everything happens on your computer: no cloud, no account, no OneDrive.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="assets/gallery-light.jpg">
  <img src="assets/gallery-dark.jpg" alt="The gallery: photos grouped by month, albums and folders on the left">
</picture>

![One photo, with a filmstrip below and a soft glow of its colors around it](assets/photo.jpg)

![Editing a photo: tools on top, filters on the right](assets/editor.jpg)

![Moments: a large card "One year ago today" above cards for trips and seasons](assets/moments.jpg)

> Early version for Windows 10 and 11 and Linux. Please [report](https://github.com/chihabMe/rustyphotos/issues) what breaks on your computer.

## How fast

With 10,000 photos the window is there after 0.13 seconds and all visible photos after 0.2. Scrolling stays
at 60 pictures per second. When you do nothing, it uses no processor time. Measured on a 2021 laptop
(Ryzen 5 5500U) running on battery in power saving mode, with previews made before.

## What it does

**Find photos**
- All photos and videos by month, with a year bar to jump through time
- Search by place, date, person, folder or file name
- Favorites, albums, and filters for kind, shape and size
- Moments: this day in other years, trips, seasons
- People: finds faces and puts photos of the same person together. It asks before it starts

**Look at photos**
- Zoom, slideshow, full screen, and up to four photos side by side
- Camera, lens, exposure, histogram, and the place on a map
- Select and copy text in photos
- Plays videos and shortens them. Makes videos from your photos
- Print, share (Windows), open with another program, set as background or lock screen

**Edit photos**
- Crop to common shapes, straighten, turn, mirror
- One-click improvement, eleven sliders, eighteen filters
- Put up to three lamps into a photo
- Blur, remove or replace the background
- Erase things you do not want in the picture
- Pen, marker, arrows, shapes and text
- Enlarge small photos up to 8 times

**Your files stay yours**
- Saving makes a copy. If you choose to replace a photo, the old version goes to the Recycle Bin / Trash
- Nothing is deleted without asking, and it goes to the bin
- The program has no code that connects to the internet. Faces, text, places and maps are all worked out on this computer
- Import from memory cards, sorted by month, without touching the card

Opens JPEG, HEIC (iPhone), PNG, WebP, GIF, SVG, BMP, TIFF and ICO, the previews inside raw files (DNG, CR2,
CR3, NEF, ARW, ORF, RW2, RAF, PEF, SRW), and common video files.

## Keys

`F1` shows them all. The most useful: arrows or `h` `j` `k` `l` to move, `Enter` to open, `Esc` to go back,
`E` to edit, `D` for favorite, `X` to select, `/` to search, `I` for details, `S` for a slideshow.

## Get it

The [releases page](https://github.com/chihabMe/rustyphotos/releases) has a Windows installer, a single
`rustyphotos.exe` that runs without installing, and a Linux build. Windows may warn that the publisher is
unknown, because the program is not signed yet.

On Linux, videos need `ffmpeg`, and selecting text needs `tesseract`.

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

- Developing raw files: only the preview from the camera is shown
- HDR photos look like normal photos
- Phones connected by cable that do not appear as a drive or folder
- Enlarging is slow without a fast processor: about a minute for a photo of 0.7 megapixels on the laptop above
- Anything that needs a server: cloud storage, web image search, pictures made from a description

## Privacy and signing

This program will not transfer any information to other networked systems unless specifically requested by the
user or the person installing or operating it.

The downloads are built from this repository by [GitHub Actions](.github/workflows/build.yml), and
[@chihabMe](https://github.com/chihabMe) approves each release. They are not signed yet. `SHA256SUMS.txt` on
the releases page lets you check a download.

## License

MIT. Not affiliated with Microsoft.

The program contains the [Inter](https://rsms.me/inter/) font, icons from [Lucide](https://lucide.dev), names
of towns from [GeoNames](https://www.geonames.org) (CC BY 4.0), coastlines from
[Natural Earth](https://www.naturalearthdata.com), and the neural networks
[U2-Net-P](https://github.com/xuebinqin/U-2-Net), [YuNet and SFace](https://github.com/opencv/opencv_zoo) and
[Real-ESRGAN](https://github.com/xinntao/Real-ESRGAN). `rustyphotos --licenses` prints all credits and
licences. The photos in the pictures above are from [Unsplash](https://unsplash.com).
