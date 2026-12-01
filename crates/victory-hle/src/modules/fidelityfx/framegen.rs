//! AMD FidelityFX frame generation (`VICTORY_FRAMEGEN=1`; off by default):
//! a frame generated between each two of the title's, from the inputs the
//! title already gives the upscaler.
//!
//! The title never asks for frame generation; it upscales with FSR every
//! frame, handing the upscaler its depth, motion vectors, jitter and camera.
//! Frame generation needs exactly those. So, with the PC upscaler serving
//! the title's (`super`):
//! - the window's swap chain is made by the frame generation library
//!   (`ffxCreateContextDescFrameGenerationSwapChainForHwndDX12`), which
//!   presents each frame of the title's and one it generates before it;
//! - right after each upscaling, its prepare step is recorded on the same
//!   host list with the same inputs (`ffxDispatchDescFrameGenerationPrepareV2`);
//! - right before each present, the frame is configured
//!   (`ffxConfigureDescFrameGeneration`): generation on for a frame that was
//!   prepared, off for one that was not (menus, loading screens, which have
//!   no upscaling), so those are shown as they are.
//!
//! The library is `amd_fidelityfx_framegeneration_dx12.dll` beside the
//! upscaler (`VICTORY_FIDELITYFX_DIR`), AMD's signed build of the SDK.
//! Without it, or if any step is refused, the presenter makes its own swap
//! chain and nothing changes.
//!
//! What the generated frames show of the HUD is interpolated as the rest
//! (no HUD-less image is passed).

use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::ID3D12CommandQueue;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_SWAP_CHAIN_DESC1, IDXGIFactory2, IDXGISwapChain3, IDXGISwapChain4,
};
use windows::core::Interface;

use super::{Backend, Call, Create, HOST_BACKEND, Header, Library, OK, Resource};

const DLL: &str = "amd_fidelityfx_framegeneration_dx12.dll";

// Description types (`ffx_framegeneration.h`, `ffx_api_framegeneration_dx12.h`).
const CREATE_FRAMEGENERATION: u64 = 0x0002_0001;
const CONFIGURE_FRAMEGENERATION: u64 = 0x0002_0002;
const PREPARE_V2: u64 = 0x0002_000c;
const SWAPCHAIN_FOR_HWND_DX12: u64 = 0x0003_0006;

/// `ffxCreateContextDescFrameGeneration`.
#[repr(C)]
struct CreateFrameGeneration {
    header: Header,
    flags: u32,
    display_size: [u32; 2],
    max_render_size: [u32; 2],
    back_buffer_format: u32,
}

/// `ffxCreateContextDescFrameGenerationSwapChainForHwndDX12`.
#[repr(C)]
struct SwapChainForHwnd {
    header: Header,
    swap_chain: *mut *mut c_void,
    hwnd: isize,
    desc: *const DXGI_SWAP_CHAIN_DESC1,
    fullscreen: *const c_void,
    factory: *mut c_void,
    queue: *mut c_void,
}

/// `ffxDispatchDescFrameGeneration`, as the swap chain hands it to the
/// generation callback (only passed on).
type GenerationCallback = unsafe extern "C" fn(desc: *mut Header, user: *mut c_void) -> u32;

/// `ffxConfigureDescFrameGeneration`.
#[repr(C)]
struct ConfigureFrameGeneration {
    header: Header,
    swap_chain: *mut c_void,
    present_callback: *const c_void,
    present_user: *mut c_void,
    generation_callback: Option<GenerationCallback>,
    generation_user: *mut c_void,
    enabled: bool,
    allow_async: bool,
    hudless: Resource,
    flags: u32,
    only_generated: bool,
    rect: [i32; 4],
    frame_id: u64,
}

/// `ffxDispatchDescFrameGenerationPrepareV2`.
#[repr(C)]
struct PrepareV2 {
    header: Header,
    frame_id: u64,
    flags: u32,
    list: *mut c_void,
    render_size: [u32; 2],
    jitter: [f32; 2],
    motion_scale: [f32; 2],
    frame_time: f32,
    reset: bool,
    near: f32,
    far: f32,
    fov_y: f32,
    metres_per_unit: f32,
    depth: Resource,
    motion: Resource,
    position: [f32; 3],
    up: [f32; 3],
    right: [f32; 3],
    forward: [f32; 3],
}

const _: () = assert!(size_of::<CreateFrameGeneration>() == 40);
const _: () = assert!(size_of::<SwapChainForHwnd>() == 64);
const _: () = assert!(size_of::<ConfigureFrameGeneration>() == 144);
const _: () = assert!(size_of::<PrepareV2>() == 232);

struct Library2 {
    _library: Library,
    create: Create,
    configure: Call,
    dispatch: Call,
}

// SAFETY: code and a module handle.
unsafe impl Send for Library2 {}
// SAFETY: as above.
unsafe impl Sync for Library2 {}

static LIBRARY: OnceLock<Library2> = OnceLock::new();

/// The swap chain's context (kept for the run) and the format of its buffers.
static SWAP_CONTEXT: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static SWAP_FORMAT: AtomicU32 = AtomicU32::new(0);

/// The frame generation context, its format, and whether making it failed.
static CONTEXT: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static CONTEXT_FORMAT: AtomicU32 = AtomicU32::new(0);
static GAVE_UP: AtomicBool = AtomicBool::new(false);

/// Calls on the frame generation context, one at a time (the title's
/// recording threads prepare, the presenter configures, the swap chain's
/// callback dispatches).
static CALLS: Mutex<()> = Mutex::new(());

/// The number of the last frame prepared (0: none yet) and of the last one
/// configured.
static PREPARED: AtomicU64 = AtomicU64::new(0);
static CONFIGURED: AtomicU64 = AtomicU64::new(0);

/// Frames prepared, configured with generation on, and off, since the start.
static COUNTS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// Whether frame generation is asked for (`VICTORY_FRAMEGEN=1`).
pub(super) fn wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_FRAMEGEN").is_some_and(|v| v == "1"))
}

/// Loads the library from `dir` and registers the presenter's hooks.
pub(super) fn start(dir: &std::path::Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    let path = std::path::absolute(dir.join(DLL)).map_err(|e| e.to_string())?;
    if !path.is_file() {
        return Err(format!("no {DLL} there"));
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let search = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
    // SAFETY: a NUL-terminated path to AMD's build beside the upscaler.
    let module = unsafe { LoadLibraryExW(wide.as_ptr(), null_mut(), search) };
    if module.is_null() {
        return Err(format!("{DLL} did not load ({})", std::io::Error::last_os_error()));
    }
    let library = Library(module);
    let find = |name: &std::ffi::CStr| {
        // SAFETY: a loaded module and a NUL-terminated name.
        unsafe { GetProcAddress(module, name.as_ptr().cast()) }
            .map(|f| f as *const c_void)
            .ok_or_else(|| format!("{DLL} has no {}", name.to_string_lossy()))
    };
    // SAFETY: the API's exports, with its signatures.
    let loaded = unsafe {
        Library2 {
            create: std::mem::transmute::<*const c_void, Create>(find(c"ffxCreateContext")?),
            configure: std::mem::transmute::<*const c_void, Call>(find(c"ffxConfigure")?),
            dispatch: std::mem::transmute::<*const c_void, Call>(find(c"ffxDispatch")?),
            _library: library,
        }
    };
    LIBRARY.set(loaded).map_err(|_| String::from("frame generation already loaded"))?;
    victory_gpu::external::set_frame_generation(victory_gpu::external::FrameGeneration { swap_chain, before_present });
    tracing::info!(folder = %dir.display(), "FidelityFX frame generation: on (VICTORY_FRAMEGEN=1)");
    Ok(())
}

/// The FidelityFX surface format of a swap chain format; 0 for one frame
/// generation is not set up for here.
fn surface_format(format: u32) -> u32 {
    match format {
        10 => 4,   // R16G16B16A16_FLOAT
        24 => 17,  // R10G10B10A2_UNORM
        26 => 16,  // R11G11B10_FLOAT
        28 => 10,  // R8G8B8A8_UNORM
        29 => 12,  // R8G8B8A8_UNORM_SRGB
        87 => 14,  // B8G8R8A8_UNORM
        91 => 15,  // B8G8R8A8_UNORM_SRGB
        _ => 0,
    }
}

/// [`victory_gpu::external::FrameGeneration::swap_chain`].
fn swap_chain(hwnd: isize, desc: &DXGI_SWAP_CHAIN_DESC1, queue: &ID3D12CommandQueue) -> Option<IDXGISwapChain3> {
    let library = LIBRARY.get()?;
    if surface_format(desc.Format.0 as u32) == 0 {
        tracing::warn!(format = desc.Format.0, "FidelityFX frame generation: the window's format is not set up for it; presenting without");
        return None;
    }
    // SAFETY: plain object creation.
    let factory: IDXGIFactory2 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }.ok()?;
    let mut made: *mut c_void = null_mut();
    let mut create = SwapChainForHwnd {
        header: Header { kind: SWAPCHAIN_FOR_HWND_DX12, next: null_mut() },
        swap_chain: &raw mut made,
        hwnd,
        desc,
        fullscreen: std::ptr::null(),
        factory: factory.as_raw(),
        queue: queue.as_raw(),
    };
    let mut context: *mut c_void = null_mut();
    // SAFETY: the SDK's creation with a description of its layout; the
    // window, factory and queue are live for the call.
    let code = unsafe { (library.create)(&raw mut context, &raw mut create.header, std::ptr::null()) };
    if code != OK || made.is_null() {
        tracing::warn!(code, "FidelityFX frame generation: the swap chain was refused; presenting without");
        return None;
    }
    // SAFETY: the SDK hands out one reference to the swap chain it made.
    let made = unsafe { IDXGISwapChain4::from_raw(made) };
    let swap_chain = made.cast::<IDXGISwapChain3>().ok()?;
    SWAP_CONTEXT.store(context, Ordering::Release);
    SWAP_FORMAT.store(desc.Format.0 as u32, Ordering::Release);
    tracing::info!(width = desc.Width, height = desc.Height, format = desc.Format.0, "FidelityFX frame generation: the window's swap chain is its");
    Some(swap_chain)
}

/// Makes the frame generation context the first time an upscaling is
/// prepared with a swap chain of the library's; `None` while there is none.
fn context(shown: [u32; 2], max_render: [u32; 2], upscale_flags: u32) -> Option<*mut c_void> {
    let made = CONTEXT.load(Ordering::Acquire);
    if !made.is_null() {
        return Some(made);
    }
    if GAVE_UP.load(Ordering::Relaxed) || SWAP_CONTEXT.load(Ordering::Acquire).is_null() {
        return None;
    }
    let library = LIBRARY.get()?;
    let format = SWAP_FORMAT.load(Ordering::Acquire);
    let device = victory_gpu::external::host_device()?;
    // The upscaler's flags that frame generation reads alike: motion vectors
    // at display size (1), jitter in them (2), inverted depth (3), infinite
    // far plane (4). The colour it generates from is the window's (not HDR).
    // Async workload support (0), for VICTORY_FRAMEGEN_ASYNC / _AB.
    let async_support = ["VICTORY_FRAMEGEN_ASYNC", "VICTORY_FRAMEGEN_AB"]
        .iter()
        .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty() && v != "0"));
    let flags = (upscale_flags & 0b1_1110) | u32::from(async_support);
    // (Alive for the run: the SDK may keep pointers from its creation.)
    let backend = Box::leak(Box::new(Backend { header: Header { kind: HOST_BACKEND, next: null_mut() }, device: device.as_raw() }));
    let create = Box::leak(Box::new(CreateFrameGeneration {
        header: Header { kind: CREATE_FRAMEGENERATION, next: &raw mut backend.header },
        flags,
        display_size: shown,
        max_render_size: max_render,
        back_buffer_format: surface_format(format),
    }));
    std::mem::forget(device.clone());
    let mut context: *mut c_void = null_mut();
    // SAFETY: the SDK's creation with descriptions of its layout.
    let code = unsafe { (library.create)(&raw mut context, &raw mut create.header, std::ptr::null()) };
    if code != OK || context.is_null() {
        GAVE_UP.store(true, Ordering::Relaxed);
        tracing::warn!(code, display = ?shown, ?max_render, flags = format_args!("{flags:#x}"), "FidelityFX frame generation: its context was refused; frames are not generated");
        return None;
    }
    CONTEXT.store(context, Ordering::Release);
    CONTEXT_FORMAT.store(format, Ordering::Release);
    tracing::info!(display = ?shown, ?max_render, flags = format_args!("{flags:#x}"), format, "FidelityFX frame generation: context made");
    Some(context)
}

/// After the title's upscaling was recorded on `list`: the prepare step on
/// the same list with its inputs (`depth`, `motion` host resources in the
/// states the upscaler read them in).
#[allow(clippy::too_many_arguments)]
pub(super) fn prepare(
    list: *mut c_void,
    shown: [u32; 2],
    max_render: [u32; 2],
    upscale_flags: u32,
    render_size: [u32; 2],
    jitter: [f32; 2],
    motion_scale: [f32; 2],
    settings: &[u32; 10],
    depth: Resource,
    motion: Resource,
) {
    let Some(library) = LIBRARY.get() else { return };
    let _one = CALLS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut context) = context(shown, max_render, upscale_flags) else { return };
    let f = |i: usize| f32::from_bits(settings[i]);
    let id = PREPARED.load(Ordering::Relaxed) + 1;
    let mut prepare = PrepareV2 {
        header: Header { kind: PREPARE_V2, next: null_mut() },
        frame_id: id,
        flags: 0,
        list,
        render_size,
        jitter,
        motion_scale,
        frame_time: f(super::FRAME_TIME),
        reset: settings[super::RESET] & 0xff != 0,
        near: f(5),
        far: f(6),
        fov_y: f(7),
        metres_per_unit: f(8),
        depth,
        motion,
        position: [0.0; 3],
        up: [0.0; 3],
        right: [0.0; 3],
        forward: [0.0; 3],
    };
    // SAFETY: the context is live; the list is open and the resources are
    // held by it.
    let code = unsafe { (library.dispatch)(&raw mut context, &raw mut prepare.header) };
    if code == OK {
        PREPARED.store(id, Ordering::Release);
        COUNTS[0].fetch_add(1, Ordering::Relaxed);
    } else {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::warn!(code, "FidelityFX frame generation: a prepare step was refused"));
    }
}

/// The swap chain's generation callback: the generation dispatched on our
/// context.
unsafe extern "C" fn generate(desc: *mut Header, _user: *mut c_void) -> u32 {
    let Some(library) = LIBRARY.get() else { return 1 };
    let mut context = CONTEXT.load(Ordering::Acquire);
    if context.is_null() {
        return 1;
    }
    let _one = CALLS.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: the description the swap chain passes, on our live context.
    let code = unsafe { (library.dispatch)(&raw mut context, desc) };
    if code == 0 {
        victory_gpu::external::frame_generated();
    }
    code
}

/// Whether frames are generated now, and on the card's async compute queue.
///
/// `VICTORY_FRAMEGEN_ASYNC=1`: generation work on async compute (overlaps
/// the title's next frame). `VICTORY_FRAMEGEN_AB=<seconds>`: a check of
/// what generation costs: phases of that length, off / on / on async, in
/// turn, each logged.
fn mode() -> (bool, bool) {
    static ASYNC: OnceLock<bool> = OnceLock::new();
    static AB: OnceLock<Option<(std::time::Instant, u64)>> = OnceLock::new();
    static PHASE: AtomicU64 = AtomicU64::new(u64::MAX);
    let allow = *ASYNC.get_or_init(|| std::env::var_os("VICTORY_FRAMEGEN_ASYNC").is_some_and(|v| v == "1"));
    let ab = AB.get_or_init(|| {
        std::env::var("VICTORY_FRAMEGEN_AB")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|&s| s > 0)
            .map(|s| (std::time::Instant::now(), s))
    });
    let Some((start, seconds)) = ab else { return (true, allow) };
    let n = start.elapsed().as_secs() / seconds;
    let phase = n % 3;
    if PHASE.swap(n, Ordering::Relaxed) != n {
        tracing::info!(phase = ["off", "on", "on async"][phase as usize], n, "FidelityFX frame generation: A/B phase");
    }
    match phase {
        0 => (false, false),
        1 => (true, false),
        _ => (true, true),
    }
}

/// [`victory_gpu::external::FrameGeneration::before_present`].
fn before_present(swap_chain: &IDXGISwapChain3, width: u32, height: u32, format: DXGI_FORMAT) {
    let Some(library) = LIBRARY.get() else { return };
    let mut context = CONTEXT.load(Ordering::Acquire);
    if context.is_null() {
        return;
    }
    let prepared = PREPARED.load(Ordering::Acquire);
    let last = CONFIGURED.load(Ordering::Relaxed);
    // On for a frame prepared since the last present, in the format the
    // context was made for.
    let (wanted_on, allow_async) = mode();
    let on = wanted_on && prepared > last && format.0 as u32 == CONTEXT_FORMAT.load(Ordering::Relaxed);
    let mut configure = ConfigureFrameGeneration {
        header: Header { kind: CONFIGURE_FRAMEGENERATION, next: null_mut() },
        swap_chain: swap_chain.as_raw(),
        present_callback: std::ptr::null(),
        present_user: null_mut(),
        generation_callback: Some(generate),
        generation_user: null_mut(),
        enabled: on,
        allow_async,
        hudless: Resource { resource: null_mut(), description: [0; 8], state: 0 },
        flags: 0,
        only_generated: false,
        rect: [0, 0, width as i32, height as i32],
        frame_id: if on { prepared } else { last },
    };
    let code = {
        let _one = CALLS.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: a description of the SDK's layout on our live context;
        // the swap chain is the library's.
        unsafe { (library.configure)(&raw mut context, &raw mut configure.header) }
    };
    if code != OK {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| tracing::warn!(code, "FidelityFX frame generation: configuring a frame was refused"));
        return;
    }
    if on {
        CONFIGURED.store(prepared, Ordering::Relaxed);
        COUNTS[1].fetch_add(1, Ordering::Relaxed);
    } else {
        COUNTS[2].fetch_add(1, Ordering::Relaxed);
    }
    let n = COUNTS[1].load(Ordering::Relaxed) + COUNTS[2].load(Ordering::Relaxed);
    if n.is_power_of_two() && n >= 64 {
        tracing::info!(
            prepared = COUNTS[0].load(Ordering::Relaxed),
            generated = COUNTS[1].load(Ordering::Relaxed),
            without = COUNTS[2].load(Ordering::Relaxed),
            "FidelityFX frame generation: presents so far"
        );
    }
}
