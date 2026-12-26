//! Playing videos. Windows does it with its own media player; elsewhere the programs
//! ffmpeg and ffplay do, if they are installed. Pictures arrive as pixels and are drawn
//! like any photo.

use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::pixels::Pixels;

type Wake = Arc<dyn Fn() + Send + Sync>;

/// The newest picture that has not been drawn yet.
#[derive(Clone, Default)]
struct Screen(Arc<Mutex<Option<Pixels>>>);

impl Screen {
    fn put(&self, p: Pixels) {
        *self.0.lock().unwrap() = Some(p);
    }
}

pub struct Player {
    screen: Screen,
    inner: imp::Inner,
}

impl Player {
    /// Starts playing right away. `size` is how large the pictures should be.
    pub fn open(
        path: &Path,
        size: (u32, u32),
        muted: bool,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Player, String> {
        let screen = Screen::default();
        let size = (size.0.max(2) & !1, size.1.max(2) & !1);
        Ok(Player {
            inner: imp::Inner::open(path, size, muted, screen.clone(), Arc::new(wake))?,
            screen,
        })
    }

    pub fn picture(&self) -> Option<Pixels> {
        self.screen.0.lock().unwrap().take()
    }

    pub fn playing(&self) -> bool {
        self.inner.playing()
    }

    pub fn toggle(&mut self) {
        if self.playing() {
            self.inner.pause();
        } else {
            // From the start again, once it has ended.
            if self.length() > 0.0 && self.position() >= self.length() - 0.15 {
                self.inner.seek(0.0);
            }
            self.inner.play();
        }
    }

    pub fn pause(&mut self) {
        self.inner.pause();
    }

    pub fn seek(&mut self, seconds: f64) {
        self.inner
            .seek(seconds.clamp(0.0, (self.length() - 0.05).max(0.0)));
    }

    pub fn mute(&mut self, on: bool) {
        self.inner.mute(on);
    }

    pub fn position(&self) -> f64 {
        self.inner.position()
    }

    /// In seconds. Zero while it is not known.
    pub fn length(&self) -> f64 {
        self.inner.length()
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    use std::io::Read;
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    const FPS: f64 = 30.0;

    pub struct Inner {
        path: PathBuf,
        size: (u32, u32),
        muted: bool,
        screen: Screen,
        wake: Wake,
        length: f64,
        /// Where it was when it last started or stopped.
        from: f64,
        run: Option<Run>,
    }

    struct Run {
        pictures: Child,
        sound: Option<Child>,
        /// When the first picture was shown.
        began: Arc<Mutex<Option<Instant>>>,
        ended: Arc<AtomicBool>,
    }

    impl Drop for Run {
        fn drop(&mut self) {
            for c in std::iter::once(&mut self.pictures).chain(&mut self.sound) {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }

    fn length(path: &Path) -> f64 {
        Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "format=duration",
                "-of",
                "csv=p=0",
            ])
            .arg(path)
            .output()
            .ok()
            .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
            .unwrap_or(0.0)
    }

    impl Inner {
        pub fn open(
            path: &Path,
            size: (u32, u32),
            muted: bool,
            screen: Screen,
            wake: Wake,
        ) -> Result<Inner, String> {
            let mut p = Inner {
                path: path.to_owned(),
                size,
                muted,
                screen,
                wake,
                length: length(path),
                from: 0.0,
                run: None,
            };
            p.start(false)?;
            Ok(p)
        }

        /// `one` only shows the picture at this place.
        fn start(&mut self, one: bool) -> Result<(), String> {
            self.run = None;
            let (w, h) = self.size;
            let at = format!("{:.3}", self.from);
            let mut c = Command::new("ffmpeg");
            c.args(["-v", "error", "-nostdin", "-ss", &at, "-i"])
                .arg(&self.path)
                .args(["-an", "-sn", "-vf"])
                .arg(format!("scale={w}:{h}:flags=bilinear,fps={FPS}"));
            if one {
                c.args(["-frames:v", "1"]);
            }
            let mut pictures = c
                .args(["-f", "rawvideo", "-pix_fmt", "rgba", "-"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| "ffmpeg is needed to play videos".to_owned())?;
            let mut out = pictures.stdout.take().ok_or("no pictures")?;
            let began = Arc::new(Mutex::new(None));
            let ended = Arc::new(AtomicBool::new(false));
            let (screen, wake) = (self.screen.clone(), self.wake.clone());
            let (b, e) = (began.clone(), ended.clone());
            std::thread::spawn(move || {
                let mut n = 0u32;
                loop {
                    let mut data = vec![0; (w * h * 4) as usize];
                    if out.read_exact(&mut data).is_err() {
                        break;
                    }
                    let began = *b.lock().unwrap().get_or_insert_with(Instant::now);
                    let due = began + Duration::from_secs_f64(f64::from(n) / FPS);
                    n += 1;
                    let now = Instant::now();
                    if due > now {
                        std::thread::sleep(due - now);
                    } else if now - due > Duration::from_millis(120) && !n.is_multiple_of(8) {
                        // Too slow: leave out pictures instead of falling behind the sound.
                        continue;
                    }
                    screen.put(Pixels { w, h, data });
                    wake();
                }
                e.store(true, Ordering::Relaxed);
                wake();
            });
            let sound = (!one && !self.muted)
                .then(|| {
                    Command::new("ffplay")
                        .args(["-v", "quiet", "-nodisp", "-autoexit", "-vn", "-sn"])
                        .args(["-ss", &at])
                        .arg(&self.path)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn()
                        .ok()
                })
                .flatten();
            if one {
                // Counts as standing still.
                std::thread::spawn(move || {
                    let _ = pictures.wait();
                });
                return Ok(());
            }
            self.run = Some(Run {
                pictures,
                sound,
                began,
                ended,
            });
            Ok(())
        }

        pub fn playing(&self) -> bool {
            self.run
                .as_ref()
                .is_some_and(|r| !r.ended.load(Ordering::Relaxed))
        }

        pub fn play(&mut self) {
            let _ = self.start(false);
        }

        pub fn pause(&mut self) {
            self.from = self.position();
            self.run = None;
        }

        pub fn seek(&mut self, to: f64) {
            let playing = self.playing();
            self.from = to;
            let _ = self.start(!playing);
        }

        pub fn mute(&mut self, on: bool) {
            self.muted = on;
            if self.playing() {
                self.from = self.position();
                let _ = self.start(false);
            }
        }

        pub fn position(&self) -> f64 {
            let Some(r) = &self.run else {
                return self.from;
            };
            if r.ended.load(Ordering::Relaxed) {
                return self.length;
            }
            let t = r
                .began
                .lock()
                .unwrap()
                .map_or(0.0, |b| b.elapsed().as_secs_f64());
            (self.from + t).min(self.length.max(self.from))
        }

        pub fn length(&self) -> f64 {
            self.length
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::Foundation::{TimeSpan, TypedEventHandler};
    use windows::Graphics::DirectX::Direct3D11::IDirect3DSurface;
    use windows::Media::Core::MediaSource;
    use windows::Media::Playback::{MediaPlaybackState, MediaPlayer};
    use windows::Storage::StorageFile;
    use windows::Win32::Graphics::Direct3D::*;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::*;
    use windows::Win32::Graphics::Dxgi::IDXGISurface;
    use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11SurfaceFromDXGISurface;
    use windows::core::{HSTRING, Interface};

    pub struct Inner {
        player: MediaPlayer,
    }

    /// Where the media player draws, and a copy the processor can read.
    struct Canvas {
        context: ID3D11DeviceContext,
        texture: ID3D11Texture2D,
        copy: ID3D11Texture2D,
        surface: IDirect3DSurface,
        size: (u32, u32),
    }
    // SAFETY: only the media player's callback uses it, one call at a time (behind a mutex).
    unsafe impl Send for Canvas {}

    impl Canvas {
        fn new((w, h): (u32, u32)) -> windows::core::Result<Canvas> {
            let mut device = None;
            let mut context = None;
            let make = |kind, device: &mut Option<ID3D11Device>, context: &mut Option<_>| {
                // SAFETY: a plain system call whose results are checked below.
                unsafe {
                    D3D11CreateDevice(
                        None,
                        kind,
                        Default::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                        None,
                        D3D11_SDK_VERSION,
                        Some(device),
                        None,
                        Some(context),
                    )
                }
            };
            // Without a usable graphics card Windows can calculate the pictures itself.
            if make(D3D_DRIVER_TYPE_HARDWARE, &mut device, &mut context).is_err() {
                // SAFETY: as above, without asking for video support.
                unsafe {
                    D3D11CreateDevice(
                        None,
                        D3D_DRIVER_TYPE_WARP,
                        Default::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        None,
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        Some(&mut context),
                    )?;
                }
            }
            let (device, context) = (device.unwrap(), context.unwrap());
            let mut d = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                ..Default::default()
            };
            let (mut texture, mut copy) = (None, None);
            // SAFETY: the descriptions are complete and the results are checked.
            unsafe {
                // The media player uses the device from its own threads.
                if let Ok(m) = device.cast::<ID3D11Multithread>() {
                    let _ = m.SetMultithreadProtected(true);
                }
                device.CreateTexture2D(&d, None, Some(&mut texture))?;
                d.Usage = D3D11_USAGE_STAGING;
                d.BindFlags = 0;
                d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                device.CreateTexture2D(&d, None, Some(&mut copy))?;
            }
            let (texture, copy) = (texture.unwrap(), copy.unwrap());
            let dxgi: IDXGISurface = texture.cast()?;
            // SAFETY: `dxgi` is a valid surface.
            let surface = unsafe { CreateDirect3D11SurfaceFromDXGISurface(&dxgi)? }.cast()?;
            Ok(Canvas {
                context,
                texture,
                copy,
                surface,
                size: (w, h),
            })
        }

        fn picture(&self, player: &MediaPlayer) -> windows::core::Result<Pixels> {
            player.CopyFrameToVideoSurface(&self.surface)?;
            let (w, h) = self.size;
            let mut data = vec![255; (w * h * 4) as usize];
            // SAFETY: the mapped memory has `RowPitch * h` bytes until it is unmapped.
            unsafe {
                self.context.CopyResource(&self.copy, &self.texture);
                let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                self.context
                    .Map(&self.copy, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
                for (y, row) in data.chunks_exact_mut(w as usize * 4).enumerate() {
                    let from = std::slice::from_raw_parts(
                        m.pData.cast::<u8>().add(y * m.RowPitch as usize),
                        w as usize * 4,
                    );
                    for (o, c) in row.chunks_exact_mut(4).zip(from.chunks_exact(4)) {
                        (o[0], o[1], o[2]) = (c[2], c[1], c[0]);
                    }
                }
                self.context.Unmap(&self.copy, 0);
            }
            Ok(Pixels { w, h, data })
        }
    }

    impl Inner {
        pub fn open(
            path: &Path,
            size: (u32, u32),
            muted: bool,
            screen: Screen,
            wake: Wake,
        ) -> Result<Inner, String> {
            let start = || -> windows::core::Result<MediaPlayer> {
                let file =
                    StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.join()?;
                let player = MediaPlayer::new()?;
                player.SetIsVideoFrameServerEnabled(true)?;
                player.SetIsMuted(muted)?;
                let canvas = Mutex::new(Canvas::new(size)?);
                let w = wake.clone();
                player.VideoFrameAvailable(&TypedEventHandler::new(
                    move |p: windows::core::Ref<MediaPlayer>, _| {
                        if let Some(p) = p.as_ref()
                            && let Ok(p) = canvas.lock().unwrap().picture(p)
                        {
                            screen.put(p);
                            w();
                        }
                        Ok(())
                    },
                ))?;
                let w = wake.clone();
                player.MediaEnded(&TypedEventHandler::new(move |_, _| {
                    w();
                    Ok(())
                }))?;
                player.SetSource(&MediaSource::CreateFromStorageFile(&file)?)?;
                player.Play()?;
                Ok(player)
            };
            start()
                .map(|player| Inner { player })
                .map_err(|e| e.message())
        }

        pub fn playing(&self) -> bool {
            self.player
                .PlaybackSession()
                .and_then(|s| s.PlaybackState())
                .is_ok_and(|s| {
                    s == MediaPlaybackState::Playing
                        || s == MediaPlaybackState::Opening
                        || s == MediaPlaybackState::Buffering
                })
        }

        pub fn play(&mut self) {
            let _ = self.player.Play();
        }

        pub fn pause(&mut self) {
            let _ = self.player.Pause();
        }

        pub fn seek(&mut self, to: f64) {
            let _ = self.player.PlaybackSession().and_then(|s| {
                s.SetPosition(TimeSpan {
                    duration: (to * 1e7) as i64,
                })
            });
        }

        pub fn mute(&mut self, on: bool) {
            let _ = self.player.SetIsMuted(on);
        }

        pub fn position(&self) -> f64 {
            self.player
                .PlaybackSession()
                .and_then(|s| s.Position())
                .map_or(0.0, |t| t.duration as f64 / 1e7)
        }

        pub fn length(&self) -> f64 {
            self.player
                .PlaybackSession()
                .and_then(|s| s.NaturalDuration())
                .map_or(0.0, |t| t.duration as f64 / 1e7)
        }
    }

    impl Drop for Inner {
        fn drop(&mut self) {
            let _ = self.player.Pause();
            let _ = self.player.Close();
        }
    }
}
