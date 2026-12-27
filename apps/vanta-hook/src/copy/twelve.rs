//! Direct3D 12's pictures, copied on the queue the game shows them from.
//!
//! A swap chain does not say which queue that is. It keeps it in itself: a
//! swap chain of our own, whose queue is known, tells where ([`learn`]).
//! What is found there in the game's is used only when it is a queue of
//! Direct3D 12 indeed.

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

use vanta_inside::page::{Page, Why, SLOTS};
use windows::core::{s, w, Interface, Result, PCWSTR};
use windows::Win32::Foundation::{E_FAIL, GENERIC_ALL};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::{
    VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_EXECUTE_READ, PAGE_PROTECTION_FLAGS,
    PAGE_READONLY, PAGE_READWRITE, PAGE_WRITECOPY,
};

use super::eleven::Share;
use super::{plain, Shape};
use crate::line::handle;
use crate::table::Unseen;

/// Where a swap chain keeps its queue, bytes from its beginning, and the
/// table of functions a queue has. 0: not known.
static AT: AtomicUsize = AtomicUsize::new(0);
static TABLE: AtomicUsize = AtomicUsize::new(0);

/// How far into a swap chain is looked.
const DEEP: usize = 4096;

type Create = unsafe extern "system" fn(
    *mut c_void,
    windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL,
    *const windows::core::GUID,
    *mut *mut c_void,
) -> windows::core::HRESULT;

/// Learns where a swap chain keeps its queue, if the game has Direct3D 12.
pub fn learn() -> Result<()> {
    // SAFETY: a query; the library stays loaded while the game uses it.
    let Ok(library) = (unsafe { GetModuleHandleW(w!("d3d12.dll")) }) else {
        return Ok(());
    };
    // SAFETY: its own function, by its name, with the arguments it has; a
    // device, a queue and a swap chain of our own, on the processor's
    // renderer: it costs the graphics card nothing.
    unsafe {
        let create = GetProcAddress(library, s!("D3D12CreateDevice")).ok_or(E_FAIL)?;
        let create: Create = std::mem::transmute(create);
        let factory: IDXGIFactory4 = CreateDXGIFactory1()?;
        let adapter: IDXGIAdapter = factory.EnumWarpAdapter()?;
        let mut device = None::<ID3D12Device>;
        let to = (&raw mut device).cast();
        create(
            adapter.as_raw(),
            D3D_FEATURE_LEVEL_11_0,
            &ID3D12Device::IID,
            to,
        )
        .ok()?;
        let device = device.ok_or(E_FAIL)?;
        let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
            Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
            ..Default::default()
        })?;
        let window = Unseen::new()?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: 8,
            Height: 8,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            ..Default::default()
        };
        let chain =
            factory.CreateSwapChainForHwnd(&queue, window.0, &raw const desc, None, None)?;
        let chain: IDXGISwapChain = chain.cast()?;
        let from = chain.as_raw() as usize;
        let known = queue.as_raw() as usize;
        let at = (0..readable(from).min(DEEP) / size_of::<usize>())
            .map(|i| i * size_of::<usize>())
            .find(|at| ((from + at) as *const usize).read() == known)
            .ok_or(E_FAIL)?;
        TABLE.store(*queue.as_raw().cast::<usize>(), SeqCst);
        AT.store(at, SeqCst);
    }
    Ok(())
}

/// How many bytes from `from` on may be read.
fn readable(from: usize) -> usize {
    let mut info = MEMORY_BASIC_INFORMATION::default();
    let size = size_of::<MEMORY_BASIC_INFORMATION>();
    // SAFETY: a query of this process's memory, a valid slot of its size.
    let got = unsafe { VirtualQuery(Some(from as *const c_void), &raw mut info, size) };
    let open = PAGE_READONLY | PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READ;
    if got == 0 || info.State != MEM_COMMIT || info.Protect & open == PAGE_PROTECTION_FLAGS(0) {
        return 0;
    }
    (info.BaseAddress as usize + info.RegionSize).saturating_sub(from)
}

/// The queue `chain` shows its pictures from.
fn queue_of(chain: &IDXGISwapChain) -> Option<ID3D12CommandQueue> {
    let (at, table) = (AT.load(SeqCst), TABLE.load(SeqCst));
    let from = chain.as_raw() as usize;
    let word = size_of::<usize>();
    if at == 0 || readable(from) < at + word {
        return None;
    }
    // SAFETY: memory that can be read, and what is there is taken for a
    // queue only when it begins as one does.
    unsafe {
        let raw = ((from + at) as *const *mut c_void).read();
        if raw.is_null() || readable(raw as usize) < word || *raw.cast::<usize>() != table {
            return None;
        }
        ID3D12CommandQueue::from_raw_borrowed(&raw).cloned()
    }
}

pub struct Kit {
    queue: ID3D12CommandQueue,
    list: ID3D12GraphicsCommandList,
    /// One for each slot: used again only once the card is through with it.
    room: Vec<ID3D12CommandAllocator>,
    textures: Vec<ID3D12Resource>,
    _shares: Vec<Share>,
    drawn: ID3D12Fence,
    read: ID3D12Fence,
}

impl Kit {
    pub fn new(
        chain: &IDXGISwapChain,
        shape: &Shape,
        page: &Page,
    ) -> std::result::Result<Self, Why> {
        // SAFETY: a live swap chain; asked for what it may not have.
        let Ok(device) = (unsafe { chain.GetDevice::<ID3D12Device>() }) else {
            return Err(Why::NotDirect3D);
        };
        let format = plain(shape.format).ok_or(Why::Kind)?;
        let queue = queue_of(chain).ok_or(Why::Foreign)?;
        Self::make(&device, queue, shape.size, format, page).map_err(|_| Why::Failed)
    }

    fn make(
        device: &ID3D12Device,
        queue: ID3D12CommandQueue,
        (w, h): (u32, u32),
        format: DXGI_FORMAT,
        page: &Page,
    ) -> Result<Self> {
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            CreationNodeMask: 1,
            VisibleNodeMask: 1,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: w.into(),
            Height: h,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            // For another device to read while this one goes on.
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET
                | D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS,
            ..Default::default()
        };
        let kind = D3D12_COMMAND_LIST_TYPE_DIRECT;
        let (mut textures, mut shares, mut room) = (Vec::new(), Vec::new(), Vec::new());
        let mut names = [0u64; SLOTS];
        // SAFETY: valid descriptions and out slots, and handles the recorder
        // gave this process; the textures' are closed with the kit.
        unsafe {
            for name in &mut names {
                let mut texture = None::<ID3D12Resource>;
                device.CreateCommittedResource(
                    &raw const heap,
                    D3D12_HEAP_FLAG_SHARED,
                    &raw const desc,
                    D3D12_RESOURCE_STATE_COMMON,
                    None,
                    &raw mut texture,
                )?;
                let texture = texture.ok_or(E_FAIL)?;
                let all = GENERIC_ALL.0;
                let share =
                    Share(device.CreateSharedHandle(&texture, None, all, PCWSTR::null())?);
                *name = share.0 .0 as usize as u64;
                shares.push(share);
                textures.push(texture);
                room.push(device.CreateCommandAllocator(kind)?);
            }
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, kind, &room[0], None)?;
            list.Close()?;
            let (mut drawn, mut read) = (None::<ID3D12Fence>, None::<ID3D12Fence>);
            device.OpenSharedHandle(handle(&page.drawn), &raw mut drawn)?;
            device.OpenSharedHandle(handle(&page.read), &raw mut read)?;
            let kit = Self {
                queue,
                list,
                room,
                textures,
                _shares: shares,
                drawn: drawn.ok_or(E_FAIL)?,
                read: read.ok_or(E_FAIL)?,
            };
            page.renew((w, h), names);
            Ok(kit)
        }
    }

    /// How far the card has drawn, and the recorder read.
    pub fn counts(&self) -> (u64, u64) {
        // SAFETY: live fences.
        unsafe {
            (
                self.drawn.GetCompletedValue(),
                self.read.GetCompletedValue(),
            )
        }
    }

    /// Waits until the card is through with picture `number`, a moment at
    /// most.
    pub fn finish(&self, number: u64) {
        for _ in 0..200 {
            if self.counts().0 >= number {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    pub fn copy(
        &self,
        chain: &IDXGISwapChain,
        slot: usize,
        number: u64,
    ) -> std::result::Result<(), Why> {
        self.record(chain, slot, number).map_err(|_| Why::Failed)
    }

    fn record(&self, chain: &IDXGISwapChain, slot: usize, number: u64) -> Result<()> {
        let (to, room) = (&self.textures[slot], &self.room[slot]);
        // SAFETY: the game's own thread, in its own call: the buffer about to
        // be shown stays, and is in the state for that before and after. The
        // slot's room is free: the card has drawn what was in it.
        unsafe {
            let now = chain.cast::<IDXGISwapChain3>()?.GetCurrentBackBufferIndex();
            let back: ID3D12Resource = chain.GetBuffer(now)?;
            room.Reset()?;
            self.list.Reset(room, None)?;
            let (shown, copied) = (
                D3D12_RESOURCE_STATE_PRESENT,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            );
            turn(&self.list, &back, shown, copied);
            self.list.CopyResource(to, &back);
            turn(&self.list, &back, copied, shown);
            self.list.Close()?;
            self.queue.ExecuteCommandLists(&[Some(self.list.cast()?)]);
            self.queue.Signal(&self.drawn, number)
        }
    }
}

/// `what` goes from one state to another.
///
/// # Safety
///
/// `what` is in the state `from`, and lives until the list has run.
unsafe fn turn(
    list: &ID3D12GraphicsCommandList,
    what: &ID3D12Resource,
    from: D3D12_RESOURCE_STATES,
    to: D3D12_RESOURCE_STATES,
) {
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
    // SAFETY: a valid barrier; its reference is let go below.
    unsafe {
        list.ResourceBarrier(std::slice::from_ref(&barrier));
        let transition = &mut *barrier.Anonymous.Transition;
        ManuallyDrop::drop(&mut transition.pResource);
    }
}
