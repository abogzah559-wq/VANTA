//! A game's pictures from inside it (`05` C7): `vanta_hook.dll`, loaded into
//! the game, copies each picture into a texture both have. Built only with
//! the feature `game-hook`, and used only for a game the user chose.
//!
//! A game that an anti-cheat watches over is never entered
//! ([`vanta_inside::refuse`]). Whatever goes wrong here is no error of the
//! recording: the compositor's way goes on.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::SeqCst;
use std::sync::Arc;
use std::time::{Duration, Instant};

use vanta_inside::page::{self, Page, State, Want, SLOTS};
use vanta_inside::refuse;
use windows::core::{s, w, Interface, Owned, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Security::SECURITY_ATTRIBUTES;
use windows::Win32::System::Diagnostics::Debug::WriteProcessMemory;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::*;
use windows::Win32::System::Performance::QueryPerformanceFrequency;
use windows::Win32::System::SystemInformation::{
    IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_UNKNOWN,
};
use windows::Win32::System::Threading::*;

use super::door::Inner;
use super::{fail, process_of, qpc_100ns, qpc_to_100ns, Bell};
use crate::source::Area;

/// The library, beside the recorder.
pub const LIBRARY: &str = "vanta_hook.dll";

/// How long the library may take to be in place.
const PATIENCE: Duration = Duration::from_secs(10);

/// What of a game's process is asked for.
const RIGHTS: PROCESS_ACCESS_RIGHTS = PROCESS_ACCESS_RIGHTS(
    PROCESS_CREATE_THREAD.0
        | PROCESS_VM_OPERATION.0
        | PROCESS_VM_WRITE.0
        | PROCESS_DUP_HANDLE.0
        | PROCESS_QUERY_LIMITED_INFORMATION.0
        | PROCESS_SYNCHRONIZE.0,
);

/// The page, as this process sees it.
struct Shared {
    _map: Owned<HANDLE>,
    page: *const Page,
}

impl Shared {
    fn new(pid: u32) -> Result<Self> {
        let name = HSTRING::from(page::name(pid));
        let size = size_of::<Page>() as u32;
        // SAFETY: a page of this size, or an error; written before anybody
        // else knows of it.
        unsafe {
            let map =
                CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, size, &name)?;
            let there = GetLastError() == ERROR_ALREADY_EXISTS;
            let map = Owned::new(map);
            if there {
                return Err(fail("the game is entered already"));
            }
            let view = MapViewOfFile(*map, FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, size as usize);
            if view.Value.is_null() {
                return Err(windows::core::Error::from_thread());
            }
            view.Value.cast::<Page>().write(Page::default());
            Ok(Self {
                _map: map,
                page: view.Value.cast::<Page>().cast_const(),
            })
        }
    }
}

impl std::ops::Deref for Shared {
    type Target = Page;

    fn deref(&self) -> &Page {
        // SAFETY: mapped in `new` until `drop`; all of it is atomics.
        unsafe { &*self.page }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        let view = MEMORY_MAPPED_VIEW_ADDRESS {
            Value: self.page.cast_mut().cast(),
        };
        // SAFETY: mapped in `new`.
        let _ = unsafe { UnmapViewOfFile(view) };
    }
}

/// Gives the game's process a handle to what `of` is; its number there.
fn give(game: HANDLE, of: HANDLE) -> Result<u64> {
    let mut there = HANDLE::default();
    // SAFETY: a live handle of this process, a valid out slot.
    unsafe {
        let same = DUPLICATE_SAME_ACCESS;
        DuplicateHandle(
            GetCurrentProcess(),
            of,
            game,
            &raw mut there,
            0,
            false,
            same,
        )?;
    }
    Ok(there.0 as usize as u64)
}

/// A handle of our own to what the game's process has under `number`.
fn take(game: HANDLE, number: u64) -> Result<Owned<HANDLE>> {
    let mut ours = HANDLE::default();
    // SAFETY: Windows checks the number; a valid out slot.
    unsafe {
        let there = HANDLE(number as usize as *mut c_void);
        let same = DUPLICATE_SAME_ACCESS;
        DuplicateHandle(
            game,
            there,
            GetCurrentProcess(),
            &raw mut ours,
            0,
            false,
            same,
        )?;
        Ok(Owned::new(ours))
    }
}

/// Intel's number as a maker of graphics cards.
const INTEL: u32 = 0x8086;

/// Whether the device is on a card this is not done with. Intel's driver
/// hung in the tests, and Windows' desktop with it (24 December 2026, UHD
/// Graphics, 27.20.100.8984).
fn is_on_intel(device: &ID3D11Device) -> Result<bool> {
    // SAFETY: plain questions to a live device.
    let desc = unsafe { device.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()? };
    Ok(desc.VendorId == INTEL)
}

/// The program of a process.
fn program_of(process: HANDLE) -> Result<PathBuf> {
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    let to = windows::core::PWSTR(path.as_mut_ptr());
    // SAFETY: a buffer of the length given.
    unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, to, &raw mut len)? };
    let path = path.get(..len as usize).unwrap_or_default();
    Ok(PathBuf::from(String::from_utf16_lossy(path)))
}

/// Whether it is a process of 64 bits as this one is.
fn is_like_us(process: HANDLE) -> bool {
    let (mut its, mut native) = (IMAGE_FILE_MACHINE::default(), IMAGE_FILE_MACHINE::default());
    // SAFETY: a live process, valid out slots.
    let asked = unsafe { IsWow64Process2(process, &raw mut its, Some(&raw mut native)) };
    asked.is_ok() && its == IMAGE_FILE_MACHINE_UNKNOWN && native == IMAGE_FILE_MACHINE_AMD64
}

/// The files of what is loaded in a process.
fn loaded(pid: u32) -> Result<Vec<String>> {
    let mut all = Vec::new();
    // SAFETY: a list of Windows', closed at the end; an entry of the size
    // it says.
    unsafe {
        let list = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid)?);
        let mut entry = MODULEENTRY32W {
            dwSize: size_of::<MODULEENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Module32FirstW(*list, &raw mut entry);
        while more.is_ok() {
            let end = entry.szExePath.iter().position(|c| *c == 0);
            let path = &entry.szExePath[..end.unwrap_or(entry.szExePath.len())];
            all.push(String::from_utf16_lossy(path));
            more = Module32NextW(*list, &raw mut entry);
        }
    }
    Ok(all)
}

/// Whether the game may be entered: asked again here, whatever the page
/// offered.
fn may_enter(game: HANDLE, pid: u32) -> Result<()> {
    if !is_like_us(game) {
        return Err(fail("the game is not of 64 bits"));
    }
    if !refuse::may_enter(&program_of(game)?) {
        return Err(fail("the game is watched over by an anti-cheat"));
    }
    let there = loaded(pid)?;
    let ours = |p: &String| {
        Path::new(p)
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(LIBRARY))
    };
    if there.iter().any(ours) {
        return Err(fail("the library is there already"));
    }
    if refuse::is_loaded(there) {
        return Err(fail("the game is watched over by an anti-cheat"));
    }
    Ok(())
}

/// Has the game load the library, and waits until it has.
fn load(game: HANDLE, library: &Path) -> Result<()> {
    let path: Vec<u16> = library.as_os_str().encode_wide().chain([0]).collect();
    let bytes = size_of_val(path.as_slice());
    // SAFETY: memory of the game's made for this alone, as long as the path;
    // the function is Windows' own, at the same address in every process of
    // 64 bits, and takes one argument as a thread does.
    unsafe {
        let load = GetProcAddress(GetModuleHandleW(w!("kernel32.dll"))?, s!("LoadLibraryW"));
        let load = load.ok_or_else(|| fail("no LoadLibraryW"))?;
        let load: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(load);
        let room = VirtualAllocEx(game, None, bytes, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        if room.is_null() {
            return Err(windows::core::Error::from_thread());
        }
        let begun =
            WriteProcessMemory(game, room, path.as_ptr().cast(), bytes, None).and_then(|()| {
                CreateRemoteThread(
                    game,
                    None::<*const SECURITY_ATTRIBUTES>,
                    0,
                    Some(load),
                    Some(room),
                    0,
                    None,
                )
            });
        let thread = match begun {
            Ok(thread) => Owned::new(thread),
            Err(e) => {
                let _ = VirtualFreeEx(game, room, 0, MEM_RELEASE);
                return Err(e);
            }
        };
        let time = PATIENCE.as_millis() as u32;
        if WaitForSingleObject(*thread, time) != WAIT_OBJECT_0 {
            // It may still read the path: that stays.
            return Err(fail("the game does not load the library"));
        }
        let _ = VirtualFreeEx(game, room, 0, MEM_RELEASE);
        let mut module = 0;
        GetExitCodeThread(*thread, &raw mut module)?;
        if module == 0 {
            return Err(fail("Windows does not load the library there"));
        }
    }
    Ok(())
}

/// A game's pictures, from inside it.
pub struct Inside {
    game: Owned<HANDLE>,
    page: Shared,
    ask: Owned<HANDLE>,
    bell: Arc<Bell>,
    device: ID3D11Device5,
    ctx: ID3D11DeviceContext4,
    drawn: ID3D11Fence,
    read: ID3D11Fence,
    /// How far `read` counts.
    reads: u64,
    begun: Instant,
    loads: std::sync::mpsc::Receiver<Result<()>>,
    /// The textures of this round of the page.
    round: u32,
    textures: Vec<ID3D11Texture2D>,
    size: (u32, u32),
    held: Option<usize>,
    /// The number of the newest picture had.
    seen: u64,
}

impl Inside {
    /// Enters the game with this window. Its pictures come later, or an
    /// error from [`Self::look`]. `bell` rings for each.
    pub fn open(
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        window: isize,
        least: i64,
        bell: &Arc<Bell>,
    ) -> Result<Self> {
        let library = std::env::current_exe().map(|p| p.with_file_name(LIBRARY));
        Self::with(
            device,
            ctx,
            window,
            least,
            bell,
            library.unwrap_or_default(),
        )
    }

    /// The same, with the library that lies here.
    pub fn with(
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        window: isize,
        least: i64,
        bell: &Arc<Bell>,
        library: PathBuf,
    ) -> Result<Self> {
        if !library.is_file() {
            return Err(fail("the library is not there"));
        }
        if is_on_intel(device)? {
            return Err(fail("not with Intel's driver"));
        }
        let pid = process_of(window).ok_or_else(|| fail("the window is gone"))?;
        // SAFETY: a process by its number; the handle is closed with this.
        let game = unsafe { Owned::new(OpenProcess(RIGHTS, false, pid)?) };
        may_enter(*game, pid)?;
        let device: ID3D11Device5 = device.cast()?;
        let ctx: ID3D11DeviceContext4 = ctx.cast()?;
        let page = Shared::new(pid)?;
        let fence = |to: &page::Handle| -> Result<ID3D11Fence> {
            let mut fence = None::<ID3D11Fence>;
            // SAFETY: a live device, valid out slots; our handle is closed
            // once the game has its own.
            unsafe {
                device.CreateFence(0, D3D11_FENCE_FLAG_SHARED, &raw mut fence)?;
                let fence = fence.ok_or_else(|| fail("no fence"))?;
                let all = GENERIC_ALL.0;
                let ours = Owned::new(fence.CreateSharedHandle(None, all, PCWSTR::null())?);
                to.store(give(*game, *ours)?, SeqCst);
                Ok(fence)
            }
        };
        let (drawn, read) = (fence(&page.drawn)?, fence(&page.read)?);
        // SAFETY: an event of this process, closed with this.
        let ask = unsafe { Owned::new(CreateEventW(None, false, false, None)?) };
        page.ask.store(give(*game, *ask)?, SeqCst);
        page.bell.store(give(*game, bell.handle())?, SeqCst);
        page.recorder.store(std::process::id(), SeqCst);
        page.window.store(window as usize as u64, SeqCst);
        let mut second = 0;
        // SAFETY: a valid out slot.
        let _ = unsafe { QueryPerformanceFrequency(&raw mut second) };
        page.least.store(least * second / 10_000_000, SeqCst);
        page.want.store(Want::Pictures as u32, SeqCst);

        // The game may take its time: on a thread.
        let (told, loads) = std::sync::mpsc::channel();
        // SAFETY: as above; the thread's own handle.
        let theirs = unsafe { Owned::new(OpenProcess(RIGHTS, false, pid)?) };
        let theirs = Sent(theirs);
        let rings = Arc::clone(bell);
        std::thread::Builder::new()
            .name("enter".into())
            .spawn(move || {
                let theirs = theirs;
                let _ = told.send(load(*theirs.0, &library));
                rings.ring();
            })
            .map_err(|_| fail("no thread"))?;
        Ok(Self {
            game,
            page,
            ask,
            bell: Arc::clone(bell),
            device,
            ctx,
            drawn,
            read,
            reads: 0,
            begun: Instant::now(),
            loads,
            round: 0,
            textures: Vec::new(),
            size: (0, 0),
            held: None,
            seen: 0,
        })
    }

    fn want(&self, want: Want) {
        self.page.want.store(want as u32, SeqCst);
        // SAFETY: a live event.
        let _ = unsafe { SetEvent(*self.ask) };
    }

    pub fn start(&mut self) {
        self.want(Want::Pictures);
    }

    pub fn stop(&mut self) {
        self.want(Want::Rest);
        self.let_go();
    }

    /// The card is told to say when it has read what is held.
    fn count(&mut self) -> Result<u64> {
        self.reads += 1;
        // SAFETY: a live fence; after what was drawn with the texture. Sent
        // at once: the library waits for no word that is still in a queue
        // here, and with none it hands no next picture over.
        unsafe {
            self.ctx.Signal(&self.read, self.reads)?;
            self.ctx.Flush();
        }
        Ok(self.reads)
    }

    fn let_go(&mut self) {
        if self.held.take().is_some() {
            if let Ok(reads) = self.count() {
                self.page.let_go(reads);
            }
        }
    }

    /// Whether its pictures come.
    pub fn is_here(&self) -> bool {
        self.held.is_some()
    }

    /// Takes the newest picture, without waiting: when it was drawn. An
    /// error when there will be none (any more).
    pub fn look(&mut self) -> Result<Option<i64>> {
        if let Ok(Err(e)) = self.loads.try_recv() {
            return Err(e);
        }
        match self.page.state() {
            State::Refused => {
                return Err(fail(&format!("not in this game: {:?}", self.page.why())))
            }
            State::Gone => return Err(fail("the library has left the game")),
            State::Absent if self.begun.elapsed() > PATIENCE => {
                return Err(fail("the library does not answer"));
            }
            _ => {}
        }
        let round = self.page.round.load(SeqCst);
        if round == 0 {
            return Ok(None);
        }
        if round != self.round && !self.open_round(round)? {
            return Ok(None);
        }
        // SAFETY: a live fence.
        let ready = unsafe { self.drawn.GetCompletedValue() };
        let Some((slot, number, at)) = self.page.hold(self.seen, ready, self.reads + 1) else {
            self.ring_when_drawn(ready);
            return Ok(None);
        };
        self.count()?;
        if self.page.round.load(SeqCst) != round {
            // The game's size changed just now: the slot is another texture's.
            self.page.let_go(self.reads);
            return Ok(None);
        }
        (self.held, self.seen) = (Some(slot), number);
        Ok(Some(qpc_to_100ns(at).min(qpc_100ns())))
    }

    /// The next picture is not drawn to its end yet: the bell rings when it
    /// is.
    fn ring_when_drawn(&self, ready: u64) {
        if let Some(number) = self.page.next_after(ready) {
            // SAFETY: a live fence and a live event.
            let _ = unsafe { self.drawn.SetEventOnCompletion(number, self.bell.handle()) };
        }
    }

    /// Opens the textures of this round. False when they are others again
    /// already.
    fn open_round(&mut self, round: u32) -> Result<bool> {
        let size = (self.page.width.load(SeqCst), self.page.height.load(SeqCst));
        let open = |slot: &page::Slot| -> Result<ID3D11Texture2D> {
            let theirs = take(*self.game, slot.texture.load(SeqCst))?;
            // SAFETY: a handle of ours; Windows checks what it is.
            unsafe { self.device.OpenSharedResource1(*theirs) }
        };
        let opened: Result<Vec<_>> = self.page.slots.iter().map(open).collect();
        if self.page.round.load(SeqCst) != round {
            self.bell.ring();
            return Ok(false);
        }
        let opened = opened?;
        debug_assert_eq!(opened.len(), SLOTS);
        self.let_go();
        self.textures = opened;
        self.size = size;
        self.round = round;
        Ok(true)
    }

    /// The picture held: all of its texture.
    pub fn picture(&self) -> Option<(&ID3D11Texture2D, Area)> {
        let texture = self.textures.get(self.held?)?;
        Some((texture, Area::whole(self.size.0, self.size.1)))
    }
}

impl Drop for Inside {
    fn drop(&mut self) {
        self.let_go();
        // SAFETY: its context is live.
        unsafe { self.ctx.Flush() };
        self.want(Want::Leave);
    }
}

impl Inner for Inside {
    fn look(&mut self) -> Result<Option<i64>> {
        self.look()
    }

    fn picture(&self) -> Option<(&ID3D11Texture2D, Area)> {
        self.picture()
    }

    fn start(&mut self) {
        self.start();
    }

    fn stop(&mut self) {
        self.stop();
    }
}

/// A handle for another thread.
struct Sent(Owned<HANDLE>);

// SAFETY: a handle may be used and closed from any thread.
unsafe impl Send for Sent {}
