//! `cargo xtask present [--seconds <n>] [--cover] [--d3d12]
//! [--no-pointer] [--fps <n>]`: a stand-in
//! for a game, to check on any PC how its frames reach the screen with
//! VANTA's surfaces over it (`04` S5, `08` T1 before the PC's own run).
//!
//! It shows a borderless window over the whole main screen and presents
//! frames through a flip-model swap chain at the display's refresh, as a
//! borderless game does (Windows may then show its buffers without the
//! compositor: independent flip). Its colour drifts slowly so every frame
//! differs, without flashing. It draws with Direct3D 11, or with
//! Direct3D 12 (`--d3d12`, as most new games do). `--cover` also shows a
//! small topmost window of its own over it, as an overlay would be;
//! `--no-pointer` hides the pointer over it, as most games do. It
//! prints its process id, then ends after `--seconds` (10) or at Escape.
//!
//! `--fps` makes it a benchmark: a picture that moves everywhere, drawn
//! again as soon as it is done, whatever the display's refresh. In its
//! first seconds it finds how much work a frame is to be for about so many
//! a second, and keeps to that: what takes of the graphics card then takes
//! of its frames (`08` T2).
//!
//! `#![allow(unsafe_code)]`: window and Direct3D calls.

use std::time::{Duration, Instant};

use windows::core::{s, w, IUnknown, Interface, HRESULT};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    ID3DBlob, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_DRIVER_TYPE_HARDWARE,
    D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11Texture2D, ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER,
    D3D11_BUFFER_DESC, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11_USAGE_DEFAULT,
    D3D11_VIEWPORT,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12CreateDevice, ID3D12CommandAllocator, ID3D12CommandList, ID3D12CommandQueue,
    ID3D12DescriptorHeap, ID3D12Device, ID3D12Fence, ID3D12GraphicsCommandList,
    ID3D12PipelineState, ID3D12Resource, D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC,
    D3D12_CPU_DESCRIPTOR_HANDLE, D3D12_DESCRIPTOR_HEAP_DESC, D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
    D3D12_FENCE_FLAG_NONE, D3D12_RESOURCE_BARRIER, D3D12_RESOURCE_BARRIER_0,
    D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, D3D12_RESOURCE_BARRIER_FLAG_NONE,
    D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, D3D12_RESOURCE_STATES, D3D12_RESOURCE_STATE_PRESENT,
    D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_TRANSITION_BARRIER,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, IDXGIFactory2, IDXGISwapChain1, IDXGISwapChain3, DXGI_CREATE_FACTORY_FLAGS,
    DXGI_PRESENT, DXGI_PRESENT_ALLOW_TEARING, DXGI_SCALING_NONE, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::Graphics::Gdi::{GetStockObject, BLACK_BRUSH, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};
use windows::Win32::System::Threading::{
    AttachThreadInput, CreateEventW, GetCurrentThreadId, WaitForSingleObject, INFINITE,
};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetForegroundWindow, GetSystemMetrics, GetWindowThreadProcessId, PeekMessageW, RegisterClassW,
    SetForegroundWindow, ShowCursor, ShowWindow, TranslateMessage, MSG, PM_REMOVE, SM_CXSCREEN,
    SM_CYSCREEN, SW_SHOW, SW_SHOWNOACTIVATE, WM_KEYDOWN, WM_LBUTTONDOWN, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

pub fn task_present(args: &[String]) -> Result<(), String> {
    let mut seconds = 10u64;
    let mut cover = false;
    let mut d3d12 = false;
    let mut no_pointer = false;
    let mut fps = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--seconds" => {
                seconds = args
                    .get(i + 1)
                    .and_then(|s| s.parse().ok())
                    .ok_or("--seconds <n>")?;
                i += 1;
            }
            "--fps" => {
                let n = args.get(i + 1).and_then(|s| s.parse::<u32>().ok());
                fps = Some(
                    n.filter(|n| (20..=500).contains(n))
                        .ok_or("--fps <20-500>")?,
                );
                i += 1;
            }
            "--cover" => cover = true,
            "--d3d12" => d3d12 = true,
            "--no-pointer" => no_pointer = true,
            other => return Err(format!("unknown argument {other}")),
        }
        i += 1;
    }
    if d3d12 && fps.is_some() {
        return Err("--fps draws with Direct3D 11".into());
    }
    // Over the whole screen, for `seconds` and no longer.
    crate::desktop_guard::start_with(crate::desktop_guard::Watch {
        covers: Duration::from_secs(seconds + 5),
        ..Default::default()
    });
    println!("present: process {}", std::process::id());
    let long = Duration::from_secs(seconds);
    run(long, cover, d3d12, no_pointer, fps).map_err(|e| e.to_string())
}

#[allow(unsafe_code)]
extern "system" fn proc_(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: the default handling of the window's own messages.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

#[allow(unsafe_code)]
fn run(
    span: Duration,
    cover: bool,
    d3d12: bool,
    no_pointer: bool,
    fps: Option<u32>,
) -> windows::core::Result<()> {
    // SAFETY: a window of this thread and its swap chain, made and ended
    // here; every pointer outlives the call it is passed to.
    unsafe {
        // The screen stays on while it runs, as a game keeps it (until it
        // ends: the request is this thread's).
        SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
        // Its pixels are the screen's: a game is not stretched by Windows.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc_),
            hInstance: instance.into(),
            lpszClassName: w!("vanta-present"),
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            ..Default::default()
        };
        RegisterClassW(&class);
        let (width, height) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let hwnd = CreateWindowExW(
            Default::default(),
            w!("vanta-present"),
            w!("VANTA present test"),
            WS_POPUP,
            0,
            0,
            width,
            height,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let _ = ShowWindow(hwnd, SW_SHOW);
        // In front, as a game the user started is: Windows lets a program
        // started from the background take the foreground only through the
        // thread that has it.
        let front = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let me = GetCurrentThreadId();
        let attached = front != 0 && front != me && AttachThreadInput(me, front, true).as_bool();
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        if attached {
            let _ = AttachThreadInput(me, front, false);
        }
        if no_pointer {
            // Hidden over its window, as a game hides it while it is
            // played (the count is this thread's: it ends with it).
            ShowCursor(false);
        }
        let covering = if cover {
            let c = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("vanta-present"),
                w!(""),
                WS_POPUP,
                width / 2 - 120,
                0,
                240,
                32,
                None,
                None,
                Some(instance.into()),
                None,
            )?;
            let _ = ShowWindow(c, SW_SHOWNOACTIVATE);
            Some(c)
        } else {
            None
        };

        let factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width as u32,
            Height: height as u32,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_NONE,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            Flags: if fps.is_some() {
                DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING.0 as u32
            } else {
                0
            },
            ..Default::default()
        };
        let mut drawing = if d3d12 {
            Drawing::D12(D12::new(&factory, hwnd, &desc)?)
        } else {
            Drawing::D11(D11::new(&factory, hwnd, &desc)?)
        };
        let mut work = match (fps, &drawing) {
            (Some(fps), Drawing::D11(d)) => Some(Work::new(&d.device, (width, height), fps)?),
            _ => None,
        };

        let start = Instant::now();
        let mut frames = 0u64;
        let mut occluded = 0u64;
        // Clicks that reached it (through a surface over it).
        let mut clicks = 0u64;
        'run: while start.elapsed() < span {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_KEYDOWN && msg.wParam.0 == usize::from(VK_ESCAPE.0) {
                    break 'run;
                }
                if msg.message == WM_LBUTTONDOWN {
                    clicks += 1;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let t = start.elapsed().as_secs_f32();
            let shade = 0.12 + 0.06 * (t * 0.7).sin();
            let status = match (&mut work, &drawing) {
                (Some(w), Drawing::D11(d)) => w.frame(d, start.elapsed())?,
                _ => drawing.frame([shade, shade * 0.9, shade * 1.2, 1.0])?,
            };
            status.ok()?;
            if status.0 != 0 {
                // DXGI_STATUS_OCCLUDED: nothing of it shows.
                occluded += 1;
            }
            frames += 1;
        }
        println!(
            "present: {frames} frames in {:.1} s, {occluded} not shown, {clicks} clicks, in front: {}",
            start.elapsed().as_secs_f32(),
            GetForegroundWindow() == hwnd
        );
        if let Some(w) = work {
            println!("present: {} steps a pixel", w.pace.steps);
        }
        if let Some(c) = covering {
            let _ = DestroyWindow(c);
        }
        SetThreadExecutionState(ES_CONTINUOUS);
        let _ = DestroyWindow(hwnd);
        Ok(())
    }
}

/// What draws the frames and presents them.
enum Drawing {
    D11(D11),
    D12(D12),
}

impl Drawing {
    /// One frame cleared to `colour` and presented, waiting for the
    /// display's refresh; what `Present` returned.
    fn frame(&mut self, colour: [f32; 4]) -> windows::core::Result<HRESULT> {
        match self {
            Self::D11(d) => d.frame(colour),
            Self::D12(d) => d.frame(colour),
        }
    }
}

struct D11 {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    chain: IDXGISwapChain1,
}

impl D11 {
    #[allow(unsafe_code)]
    fn new(
        factory: &IDXGIFactory2,
        hwnd: HWND,
        desc: &DXGI_SWAP_CHAIN_DESC1,
    ) -> windows::core::Result<Self> {
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        // SAFETY: the out-pointers live through the call; the window is
        // this thread's.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.ok_or_else(windows::core::Error::empty)?;
            let context = context.ok_or_else(windows::core::Error::empty)?;
            let chain = factory.CreateSwapChainForHwnd(&device, hwnd, desc, None, None)?;
            Ok(Self {
                device,
                context,
                chain,
            })
        }
    }

    #[allow(unsafe_code)]
    fn frame(&mut self, colour: [f32; 4]) -> windows::core::Result<HRESULT> {
        // SAFETY: the device's own objects; the view lives through the
        // clear.
        unsafe {
            // The flip model discards the buffers: each frame binds the
            // current one again.
            let buffer: ID3D11Texture2D = self.chain.GetBuffer(0)?;
            let mut target: Option<ID3D11RenderTargetView> = None;
            self.device
                .CreateRenderTargetView(&buffer, None, Some(&mut target))?;
            let target = target.ok_or_else(windows::core::Error::empty)?;
            self.context.ClearRenderTargetView(&target, &colour);
            Ok(self.chain.Present(1, DXGI_PRESENT(0)))
        }
    }
}

/// How much work a frame is, from how long frames took.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Pace {
    /// So many a second are wanted.
    fps: u32,
    steps: u32,
    /// Frames, and when counting them began, seconds.
    frames: u32,
    from: f32,
}

impl Pace {
    /// Once so many seconds have passed, the work stays as it is.
    const FOUND: f32 = 12.0;
    /// Never so much that Windows takes the graphics card for hung.
    const MOST: u32 = 20_000;

    fn new(fps: u32) -> Self {
        Self {
            fps,
            steps: 4,
            frames: 0,
            from: 0.0,
        }
    }

    /// A frame was drawn; it is `now` seconds since the first.
    fn drawn(&mut self, now: f32) {
        if now >= Self::FOUND {
            return;
        }
        self.frames += 1;
        let took = now - self.from;
        if took < 0.5 || self.frames < 8 {
            return;
        }
        let is = self.frames as f32 / took;
        // Little by little: the first guesses are far off.
        let by = (is / self.fps as f32).clamp(0.25, 4.0);
        let steps = (self.steps as f32 * by).round();
        self.steps = (steps as u32).clamp(1, Self::MOST);
        (self.frames, self.from) = (0, now);
    }
}

/// A picture that moves everywhere, so much work a pixel.
struct Work {
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    ask: ID3D11Buffer,
    size: (i32, i32),
    pace: Pace,
}

const PICTURE: &str = r"
cbuffer Ask : register(b0) { uint steps; float time; float2 size; };
float4 vertex(uint i : SV_VertexID) : SV_Position {
    return float4(i == 1 ? 3 : -1, i == 2 ? -3 : 1, 0, 1);
}
float4 pixel(float4 at : SV_Position) : SV_Target {
    float2 p = at.xy / size.y * 4 - 2;
    float far = 0;
    [loop] for (uint i = 0; i < steps; i++) {
        p = float2(sin(p.y * 1.7 + time * 0.2 + i % 5), cos(p.x * 1.3 - time * 0.3)) * 1.6;
        far += abs(p.x * p.y);
    }
    far /= max(steps, 1);
    return float4(0.10 + 0.25 * far, 0.14 + 0.10 * abs(p.x), 0.22 + 0.10 * abs(p.y), 1);
}
";

impl Work {
    #[allow(unsafe_code)]
    fn new(device: &ID3D11Device, size: (i32, i32), fps: u32) -> windows::core::Result<Self> {
        let code = |name, kind| {
            let (mut made, mut says) = (None, None);
            // SAFETY: the text and the names live through the call.
            unsafe {
                D3DCompile(
                    PICTURE.as_ptr().cast(),
                    PICTURE.len(),
                    None,
                    None,
                    None,
                    name,
                    kind,
                    0,
                    0,
                    &mut made,
                    Some(&mut says),
                )?;
            }
            made.ok_or_else(windows::core::Error::empty)
        };
        // SAFETY: the bytes are the blob's, which lives beside them.
        let bytes = |b: &ID3DBlob| unsafe {
            std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize())
        };
        let (v, p): (ID3DBlob, ID3DBlob) = (
            code(s!("vertex"), s!("vs_5_0"))?,
            code(s!("pixel"), s!("ps_5_0"))?,
        );
        let (mut vertex, mut pixel, mut ask) = (None, None, None);
        // SAFETY: the out-pointers live through the calls.
        unsafe {
            device.CreateVertexShader(bytes(&v), None, Some(&mut vertex))?;
            device.CreatePixelShader(bytes(&p), None, Some(&mut pixel))?;
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: 16,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            device.CreateBuffer(&desc, None, Some(&mut ask))?;
        }
        let none = windows::core::Error::empty;
        Ok(Self {
            vertex: vertex.ok_or_else(none)?,
            pixel: pixel.ok_or_else(none)?,
            ask: ask.ok_or_else(none)?,
            size,
            pace: Pace::new(fps),
        })
    }

    #[allow(unsafe_code)]
    fn frame(&mut self, d: &D11, since: Duration) -> windows::core::Result<HRESULT> {
        let now = since.as_secs_f32();
        let ask = [
            self.pace.steps.to_ne_bytes(),
            now.to_ne_bytes(),
            (self.size.0 as f32).to_ne_bytes(),
            (self.size.1 as f32).to_ne_bytes(),
        ];
        // SAFETY: the device's own objects; `ask` is as long as its buffer.
        let status = unsafe {
            let buffer: ID3D11Texture2D = d.chain.GetBuffer(0)?;
            let mut target: Option<ID3D11RenderTargetView> = None;
            d.device
                .CreateRenderTargetView(&buffer, None, Some(&mut target))?;
            let c = &d.context;
            c.UpdateSubresource(&self.ask, 0, None, ask.as_ptr().cast(), 0, 0);
            c.OMSetRenderTargets(Some(&[target]), None);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: self.size.0 as f32,
                Height: self.size.1 as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]));
            c.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.vertex, None);
            c.PSSetShader(&self.pixel, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.ask.clone())]));
            c.Draw(3, 0);
            d.chain.Present(0, DXGI_PRESENT_ALLOW_TEARING)
        };
        self.pace.drawn(now);
        Ok(status)
    }
}

/// Direct3D 12: a queue, one command list that clears the buffer in front,
/// and a fence each frame waits on (a frame at a time, enough here).
struct D12 {
    queue: ID3D12CommandQueue,
    chain: IDXGISwapChain3,
    buffers: Vec<ID3D12Resource>,
    views: Vec<D3D12_CPU_DESCRIPTOR_HANDLE>,
    _heap: ID3D12DescriptorHeap,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    value: u64,
    done: HANDLE,
}

impl D12 {
    #[allow(unsafe_code)]
    fn new(
        factory: &IDXGIFactory2,
        hwnd: HWND,
        desc: &DXGI_SWAP_CHAIN_DESC1,
    ) -> windows::core::Result<Self> {
        // SAFETY: every object is made here and kept by the result; the
        // window is this thread's.
        unsafe {
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(None::<&IUnknown>, D3D_FEATURE_LEVEL_11_0, &mut device)?;
            let device = device.ok_or_else(windows::core::Error::empty)?;
            let queue: ID3D12CommandQueue =
                device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    ..Default::default()
                })?;
            let chain: IDXGISwapChain3 = factory
                .CreateSwapChainForHwnd(&queue, hwnd, desc, None, None)?
                .cast()?;
            let heap: ID3D12DescriptorHeap =
                device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                    NumDescriptors: desc.BufferCount,
                    ..Default::default()
                })?;
            let step =
                device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) as usize;
            let first = heap.GetCPUDescriptorHandleForHeapStart();
            let mut buffers = Vec::new();
            let mut views = Vec::new();
            for i in 0..desc.BufferCount {
                let buffer: ID3D12Resource = chain.GetBuffer(i)?;
                let view = D3D12_CPU_DESCRIPTOR_HANDLE {
                    ptr: first.ptr + i as usize * step,
                };
                device.CreateRenderTargetView(&buffer, None, view);
                buffers.push(buffer);
                views.push(view);
            }
            let allocator: ID3D12CommandAllocator =
                device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(
                0,
                D3D12_COMMAND_LIST_TYPE_DIRECT,
                &allocator,
                None::<&ID3D12PipelineState>,
            )?;
            list.Close()?;
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            let done = CreateEventW(None, false, false, None)?;
            Ok(Self {
                queue,
                chain,
                buffers,
                views,
                _heap: heap,
                allocator,
                list,
                fence,
                value: 0,
                done,
            })
        }
    }

    #[allow(unsafe_code)]
    fn frame(&mut self, colour: [f32; 4]) -> windows::core::Result<HRESULT> {
        // SAFETY: the queue's own objects; the previous frame finished
        // (its fence was waited on), so the allocator may be reset.
        unsafe {
            let i = self.chain.GetCurrentBackBufferIndex() as usize;
            self.allocator.Reset()?;
            self.list
                .Reset(&self.allocator, None::<&ID3D12PipelineState>)?;
            let buffer = &self.buffers[i];
            self.list.ResourceBarrier(&[transition(
                buffer,
                D3D12_RESOURCE_STATE_PRESENT,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            )]);
            self.list
                .ClearRenderTargetView(self.views[i], &colour, None);
            self.list.ResourceBarrier(&[transition(
                buffer,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_PRESENT,
            )]);
            self.list.Close()?;
            self.queue
                .ExecuteCommandLists(&[Some(self.list.cast::<ID3D12CommandList>()?)]);
            let status = self.chain.Present(1, DXGI_PRESENT(0));
            self.value += 1;
            self.queue.Signal(&self.fence, self.value)?;
            if self.fence.GetCompletedValue() < self.value {
                self.fence.SetEventOnCompletion(self.value, self.done)?;
                WaitForSingleObject(self.done, INFINITE);
            }
            Ok(status)
        }
    }
}

impl Drop for D12 {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: the event made in `new`, closed once.
        unsafe {
            let _ = CloseHandle(self.done);
        }
    }
}

/// A barrier moving `resource` from `before` to `after`. It borrows the
/// resource (no reference is added, none is released).
#[allow(unsafe_code)]
fn transition(
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                // SAFETY: the same pointer, kept from being released by
                // `ManuallyDrop`; the barrier is used while `resource` lives.
                pResource: unsafe { std::mem::transmute_copy(resource) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_work_is_found_and_stays() {
        // A card that does 400 000 steps a second and 1 ms beside them.
        let mut pace = Pace::new(120);
        let mut now = 0.0f32;
        let mut found = 0;
        while now < 30.0 {
            now += 0.001 + pace.steps as f32 / 400_000.0;
            pace.drawn(now);
            if now >= Pace::FOUND && found == 0 {
                found = pace.steps;
            }
        }
        let fps = 1.0 / (0.001 + found as f32 / 400_000.0);
        assert!((fps - 120.0).abs() < 6.0, "{fps} with {found}");
        assert_eq!(pace.steps, found, "it changed after");
    }

    #[test]
    fn a_slow_card_gets_the_least_of_it() {
        let mut pace = Pace::new(500);
        let mut now = 0.0;
        while now < 13.0 {
            now += 0.09;
            pace.drawn(now);
        }
        assert_eq!(pace.steps, 1);
    }
}
