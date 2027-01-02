//! Every picture a screen shows, one after the other, through DXGI's desktop
//! duplication: a screen copied now and then misses the one frame in which
//! something blinks.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use windows::core::Interface;
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BOX,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput1, IDXGIResource, DXGI_ERROR_WAIT_TIMEOUT,
    DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

/// One picture, every `STEP`th pixel of it each way.
pub struct Frame {
    /// When it was shown, ms from the start.
    pub at: f64,
    width: u32,
    bgra: Vec<[u8; 4]>,
}

/// How far apart the pixels kept are.
pub const STEP: i32 = 4;

impl Frame {
    /// How much of it is as `is` says, 0 to 1.
    pub fn share(&self, is: impl Fn([u8; 4]) -> bool) -> f64 {
        let n = self.bgra.iter().filter(|p| is(**p)).count();
        n as f64 / self.bgra.len().max(1) as f64
    }

    pub fn write(&self, file: &std::path::Path) {
        let height = self.bgra.len() as u32 / self.width;
        image::RgbImage::from_fn(self.width, height, |x, y| {
            let p = self.bgra[(y * self.width + x) as usize];
            image::Rgb([p[2], p[1], p[0]])
        })
        .save(file)
        .unwrap();
    }

    /// Its mean red less its mean blue.
    pub fn warmth(&self) -> f64 {
        let sum: i64 = self
            .bgra
            .iter()
            .map(|p| i64::from(p[2]) - i64::from(p[0]))
            .sum();
        sum as f64 / self.bgra.len().max(1) as f64
    }
}

/// The pictures of a rectangle of one screen while it lives.
pub struct Frames {
    stop: Arc<AtomicBool>,
    taking: Option<std::thread::JoinHandle<Vec<Frame>>>,
}

impl Frames {
    /// Watches `rect` (screen pixels), once the first picture is there.
    pub fn of(rect: RECT) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let (ready, wait) = mpsc::channel();
        let ends = stop.clone();
        let taking = std::thread::spawn(move || take(rect, &ends, &ready));
        wait.recv_timeout(Duration::from_secs(10))
            .expect("the screen can be watched");
        Self {
            stop,
            taking: Some(taking),
        }
    }

    pub fn end(mut self) -> Vec<Frame> {
        self.stop.store(true, Ordering::Relaxed);
        self.taking.take().unwrap().join().unwrap()
    }
}

/// Milliseconds on the clock the pictures are dated by.
pub fn now_ms() -> f64 {
    let (mut count, mut per_second) = (0, 0);
    // SAFETY: out pointers.
    unsafe {
        QueryPerformanceCounter(&mut count).unwrap();
        QueryPerformanceFrequency(&mut per_second).unwrap();
    }
    count as f64 * 1000.0 / per_second as f64
}

/// The output that shows `rect`'s middle, and a device of its card.
fn output(rect: RECT) -> (IDXGIOutput1, RECT, ID3D11Device, ID3D11DeviceContext) {
    let (x, y) = ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2);
    // SAFETY: plain questions of DXGI's; out pointers.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().unwrap();
        for a in 0.. {
            let adapter = factory.EnumAdapters1(a).expect("a screen there");
            for o in 0.. {
                let Ok(output) = adapter.EnumOutputs(o) else {
                    break;
                };
                let screen = output.GetDesc().unwrap().DesktopCoordinates;
                if !((screen.left..screen.right).contains(&x)
                    && (screen.top..screen.bottom).contains(&y))
                {
                    continue;
                }
                let (mut device, mut context) = (None, None);
                D3D11CreateDevice(
                    &adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
                .unwrap();
                return (
                    output.cast().unwrap(),
                    screen,
                    device.unwrap(),
                    context.unwrap(),
                );
            }
        }
    }
    unreachable!()
}

fn take(rect: RECT, stop: &AtomicBool, ready: &mpsc::Sender<()>) -> Vec<Frame> {
    let (output, screen, device, context) = output(rect);
    let (left, top) = (rect.left - screen.left, rect.top - screen.top);
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    let mut frames = Vec::new();
    let mut staging: Option<ID3D11Texture2D> = None;
    // SAFETY: the duplication, its textures and the mapped one are this
    // thread's own; only what the mapped texture holds is read.
    unsafe {
        let duplication = output.DuplicateOutput(&device).unwrap();
        while !stop.load(Ordering::Relaxed) {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;
            match duplication.AcquireNextFrame(50, &mut info, &mut resource) {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => continue,
                Err(e) => panic!("the screen is not handed over: {e}"),
            }
            // Only the pointer moved.
            if info.LastPresentTime == 0 && staging.is_some() {
                duplication.ReleaseFrame().unwrap();
                continue;
            }
            let picture: ID3D11Texture2D = resource.unwrap().cast().unwrap();
            let copy = staging.get_or_insert_with(|| {
                let mut of = D3D11_TEXTURE2D_DESC::default();
                picture.GetDesc(&mut of);
                let of = D3D11_TEXTURE2D_DESC {
                    Width: width as u32,
                    Height: height as u32,
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                    ..of
                };
                let mut made = None;
                device.CreateTexture2D(&of, None, Some(&mut made)).unwrap();
                made.unwrap()
            });
            // Only the rectangle: a whole screen takes longer than a frame.
            let part = D3D11_BOX {
                left: left as u32,
                top: top as u32,
                front: 0,
                right: (left + width) as u32,
                bottom: (top + height) as u32,
                back: 1,
            };
            context.CopySubresourceRegion(&*copy, 0, 0, 0, 0, &picture, 0, Some(&part));
            duplication.ReleaseFrame().unwrap();
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            context
                .Map(&*copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .unwrap();
            let mut bgra = Vec::with_capacity((width / STEP * height / STEP) as usize);
            for y in (0..height).step_by(STEP as usize) {
                let row = mapped
                    .pData
                    .cast::<u8>()
                    .add(y as usize * mapped.RowPitch as usize)
                    .cast::<[u8; 4]>();
                for x in (0..width).step_by(STEP as usize) {
                    bgra.push(*row.add(x as usize));
                }
            }
            context.Unmap(&*copy, 0);
            let mut per_second = 0;
            QueryPerformanceFrequency(&mut per_second).unwrap();
            let _ = ready.send(());
            // The first one handed over can be empty.
            if info.LastPresentTime == 0 {
                continue;
            }
            frames.push(Frame {
                at: info.LastPresentTime as f64 * 1000.0 / per_second as f64,
                width: (width as u32).div_ceil(STEP as u32),
                bgra,
            });
        }
    }
    frames
}
