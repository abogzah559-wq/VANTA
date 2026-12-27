//! A small game: a window filled with one colour a picture, which is the
//! picture's number. It does what it is told on its input, and answers on
//! its output.

use std::ffi::c_void;
use std::io::BufRead;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicPtr, Ordering::SeqCst};
use std::sync::mpsc;

use windows::core::{w, Interface, HRESULT};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{VirtualProtect, PAGE_PROTECTION_FLAGS, PAGE_READWRITE};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Which game this program is to be.
pub const KIND: &str = "VANTA_TEST_GAME";

/// The colour of picture `n`: its number in red and green.
fn colour(n: u64) -> [f32; 4] {
    let part = |v: u64| (v & 255) as f32 / 255.0;
    [part(n), part(n >> 8), 90.0 / 255.0, 1.0]
}

/// The number a pixel says.
pub fn number(px: [u8; 4], format: DXGI_FORMAT) -> u64 {
    let (r, b) = match format {
        DXGI_FORMAT_B8G8R8A8_UNORM => (px[2], px[0]),
        DXGI_FORMAT_R8G8B8A8_UNORM => (px[0], px[2]),
        other => panic!("pictures in {other:?}"),
    };
    assert_eq!(b, 90, "a picture of the game's");
    u64::from(r) | u64::from(px[1]) << 8
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: the ordinary answers of a window, with its own arguments.
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

fn window() -> HWND {
    // SAFETY: a class and a window of this thread. It never takes the focus.
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            lpszClassName: w!("vanta-hook-test"),
            ..Default::default()
        };
        RegisterClassW(&raw const class);
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("vanta-hook-test"),
            w!("VANTA test game"),
            WS_POPUP,
            40,
            40,
            640,
            360,
            None,
            None,
            None,
            None,
        )
        .inspect(|h| {
            let _ = ShowWindow(*h, SW_SHOWNOACTIVATE);
        })
        .unwrap()
    }
}

/// What draws.
trait Draws {
    fn chain(&self) -> &IDXGISwapChain3;
    fn draw(&mut self, n: u64);
    fn resize(&mut self, w: u32, h: u32);
}

fn desc(format: DXGI_FORMAT) -> DXGI_SWAP_CHAIN_DESC1 {
    DXGI_SWAP_CHAIN_DESC1 {
        Width: 640,
        Height: 360,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        ..Default::default()
    }
}

/// Asked for by hand, on a PC where that may be tried.
fn on_the_card() -> bool {
    std::env::var_os("VANTA_HOOK_ON_CARD").is_some()
}

/// The processor as a graphics card, for Direct3D 11.
pub fn eleven() -> (ID3D11Device, ID3D11DeviceContext) {
    let (mut device, mut ctx) = (None, None);
    let kind = if on_the_card() {
        D3D_DRIVER_TYPE_HARDWARE
    } else {
        D3D_DRIVER_TYPE_WARP
    };
    // SAFETY: a set-up call with valid arguments.
    unsafe {
        D3D11CreateDevice(
            None,
            kind,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&raw mut device),
            None,
            Some(&raw mut ctx),
        )
        .unwrap();
    }
    (device.unwrap(), ctx.unwrap())
}

struct Eleven {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    chain: IDXGISwapChain3,
}

impl Eleven {
    fn new(window: HWND, format: DXGI_FORMAT) -> Self {
        // SAFETY: set-up calls with valid arguments.
        unsafe {
            let (device, ctx) = eleven();
            let factory: IDXGIFactory2 = CreateDXGIFactory1().unwrap();
            let desc = desc(format);
            let chain = factory
                .CreateSwapChainForHwnd(&device, window, &raw const desc, None, None)
                .unwrap();
            Self {
                device,
                ctx,
                chain: chain.cast().unwrap(),
            }
        }
    }
}

impl Draws for Eleven {
    fn chain(&self) -> &IDXGISwapChain3 {
        &self.chain
    }

    fn draw(&mut self, n: u64) {
        // SAFETY: a live device and its own swap chain.
        unsafe {
            let back: ID3D11Texture2D = self.chain.GetBuffer(0).unwrap();
            let mut view = None;
            self.device
                .CreateRenderTargetView(&back, None, Some(&raw mut view))
                .unwrap();
            self.ctx.ClearRenderTargetView(&view.unwrap(), &colour(n));
        }
    }

    fn resize(&mut self, w: u32, h: u32) {
        // SAFETY: nothing of ours holds a buffer now.
        unsafe {
            self.ctx.ClearState();
            self.ctx.Flush();
            let none = DXGI_SWAP_CHAIN_FLAG(0);
            self.chain
                .ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, none)
                .expect("the game's pictures get another size");
        }
    }
}

struct Twelve {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    room: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    heap: ID3D12DescriptorHeap,
    fence: ID3D12Fence,
    count: u64,
    chain: IDXGISwapChain3,
}

impl Twelve {
    fn new(window: HWND) -> Self {
        // SAFETY: set-up calls with valid arguments.
        unsafe {
            let mut device = None::<ID3D12Device>;
            let factory: IDXGIFactory4 = CreateDXGIFactory1().unwrap();
            let adapter: IDXGIAdapter = if on_the_card() {
                factory.EnumAdapters(0).unwrap()
            } else {
                factory.EnumWarpAdapter().unwrap()
            };
            D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_11_0, &raw mut device).unwrap();
            let device = device.unwrap();
            let direct = D3D12_COMMAND_LIST_TYPE_DIRECT;
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: direct,
                    ..Default::default()
                })
                .unwrap();
            let room: ID3D12CommandAllocator = device.CreateCommandAllocator(direct).unwrap();
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, direct, &room, None).unwrap();
            list.Close().unwrap();
            let heap = device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                    NumDescriptors: 1,
                    ..Default::default()
                })
                .unwrap();
            let factory: IDXGIFactory2 = CreateDXGIFactory1().unwrap();
            let desc = desc(DXGI_FORMAT_R8G8B8A8_UNORM);
            let chain = factory
                .CreateSwapChainForHwnd(&queue, window, &raw const desc, None, None)
                .unwrap();
            Self {
                fence: device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap(),
                device,
                queue,
                room,
                list,
                heap,
                count: 0,
                chain: chain.cast().unwrap(),
            }
        }
    }

    /// Until the card has done all it was told.
    fn finish(&mut self) {
        self.count += 1;
        // SAFETY: an event of this process, waited for and closed.
        unsafe {
            self.queue.Signal(&self.fence, self.count).unwrap();
            let done = CreateEventW(None, false, false, None).unwrap();
            self.fence.SetEventOnCompletion(self.count, done).unwrap();
            WaitForSingleObject(done, INFINITE);
            windows::Win32::Foundation::CloseHandle(done).unwrap();
        }
    }

    fn turn(&self, what: &ID3D12Resource, from: D3D12_RESOURCE_STATES, to: D3D12_RESOURCE_STATES) {
        let mut barrier = D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                    pResource: ManuallyDrop::new(Some(what.clone())),
                    Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                    StateBefore: from,
                    StateAfter: to,
                }),
            },
        };
        // SAFETY: a valid barrier; its reference is let go.
        unsafe {
            self.list.ResourceBarrier(std::slice::from_ref(&barrier));
            let transition = &mut *barrier.Anonymous.Transition;
            ManuallyDrop::drop(&mut transition.pResource);
        }
    }
}

impl Draws for Twelve {
    fn chain(&self) -> &IDXGISwapChain3 {
        &self.chain
    }

    fn draw(&mut self, n: u64) {
        self.finish();
        // SAFETY: the card is through with the list and its room.
        unsafe {
            let i = self.chain.GetCurrentBackBufferIndex();
            let back: ID3D12Resource = self.chain.GetBuffer(i).unwrap();
            let view = self.heap.GetCPUDescriptorHandleForHeapStart();
            self.device.CreateRenderTargetView(&back, None, view);
            self.room.Reset().unwrap();
            self.list.Reset(&self.room, None).unwrap();
            let (shown, drawn) = (
                D3D12_RESOURCE_STATE_PRESENT,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            );
            self.turn(&back, shown, drawn);
            self.list.ClearRenderTargetView(view, &colour(n), None);
            self.turn(&back, drawn, shown);
            self.list.Close().unwrap();
            let list: ID3D12CommandList = self.list.cast().unwrap();
            self.queue.ExecuteCommandLists(&[Some(list)]);
        }
    }

    fn resize(&mut self, w: u32, h: u32) {
        self.finish();
        // SAFETY: nothing of ours holds a buffer now.
        unsafe {
            let none = DXGI_SWAP_CHAIN_FLAG(0);
            self.chain
                .ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, none)
                .expect("the game's pictures get another size");
        }
    }
}

/// The addresses of the functions the library replaces.
fn table(chain: &IDXGISwapChain3) -> [usize; 4] {
    // SAFETY: a swap chain begins with the address of its table, which is
    // longer than this.
    let of = |i: usize| unsafe {
        let table = *chain.as_raw().cast::<*const usize>();
        table.add(i).read_volatile()
    };
    [of(8), of(13), of(22), of(39)]
}

static WINDOWS_OWN: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

type Present = unsafe extern "system" fn(*mut c_void, u32, DXGI_PRESENT) -> HRESULT;

unsafe extern "system" fn between(chain: *mut c_void, sync: u32, flags: DXGI_PRESENT) -> HRESULT {
    // SAFETY: Windows' own, kept in `get_between`.
    unsafe {
        let own: Present = std::mem::transmute(WINDOWS_OWN.load(SeqCst));
        own(chain, sync, flags)
    }
}

/// Another program was here first.
fn get_between(chain: &IDXGISwapChain3) {
    // SAFETY: an entry of the table, writable while it is written.
    unsafe {
        let entry = (*chain.as_raw().cast::<*mut *mut c_void>()).add(8);
        let mut was = PAGE_PROTECTION_FLAGS(0);
        VirtualProtect(entry.cast(), 8, PAGE_READWRITE, &raw mut was).unwrap();
        WINDOWS_OWN.store(entry.read(), SeqCst);
        entry.write_volatile(between as Present as *mut c_void);
        VirtualProtect(entry.cast(), 8, was, &raw mut was).unwrap();
    }
}

pub fn play(kind: &str) {
    let window = window();
    let mut game: Box<dyn Draws> = match kind {
        "12" => Box::new(Twelve::new(window)),
        "light" => Box::new(Eleven::new(window, DXGI_FORMAT_R16G16B16A16_FLOAT)),
        _ => Box::new(Eleven::new(window, DXGI_FORMAT_B8G8R8A8_UNORM)),
    };
    if kind == "foreign" {
        get_between(game.chain());
    }
    let before = table(game.chain());
    let (tx, told) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                return;
            }
        }
        // The tests are gone: so is the game.
        std::process::exit(3);
    });
    println!("\ngame: window {}", window.0 as isize);
    let mut n = 0;
    loop {
        // SAFETY: this thread's messages.
        unsafe {
            let mut m = MSG::default();
            while PeekMessageW(&raw mut m, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&raw const m);
            }
        }
        for line in told.try_iter() {
            let words: Vec<&str> = line.split_whitespace().collect();
            match words[..] {
                ["size", w, h] => {
                    let (w, h): (u32, u32) = (w.parse().unwrap(), h.parse().unwrap());
                    let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
                    // SAFETY: this thread's own window.
                    unsafe { SetWindowPos(window, None, 0, 0, w as i32, h as i32, flags).unwrap() };
                    game.resize(w, h);
                }
                ["drawn"] => println!("\ngame: drawn {n}"),
                ["library"] => {
                    // SAFETY: a question about this process.
                    let there = unsafe { GetModuleHandleW(w!("vanta_hook.dll")) }.is_ok();
                    println!("\ngame: library {}", if there { "there" } else { "gone" });
                }
                ["table"] => {
                    let same = table(game.chain()) == before;
                    println!("\ngame: table {}", if same { "same" } else { "another" });
                }
                ["end"] => return,
                _ => panic!("what is {line}?"),
            }
        }
        n += 1;
        game.draw(n);
        // SAFETY: a live swap chain.
        unsafe { game.chain().Present(1, DXGI_PRESENT(0)).ok().unwrap() };
    }
}
