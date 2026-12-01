//! Host work that a host library records into a title's command list in
//! place of a console one (the host's FidelityFX upscaler, say): the host
//! device, a title texture's host copy in the state the library is told,
//! and the host list itself.

use windows::Win32::Graphics::Direct3D12::{
    ID3D12Device, ID3D12GraphicsCommandList, ID3D12Resource,
};

use crate::object::This;

/// The host D3D12 device, created on first use; `None` without a host GPU.
pub fn host_device() -> Option<ID3D12Device> {
    crate::host::host().map(|h| h.device.clone())
}

/// The active host list for one synchronous external recording call.
pub struct Recording<'a>(&'a crate::host::HostList);

impl Recording<'_> {
    /// Move a title texture to the state the provider will see. The list
    /// holds the backing resource through submission.
    pub fn texture(&self, resource: This, state: u32) -> Option<(ID3D12Resource, u32)> {
        let texture = crate::resource::host_resource(resource)?.clone();
        crate::list::ensure_state(self.0, resource, state);
        let state = crate::host::legal_state(&texture, state);
        Some((texture, state))
    }

    /// Prepare aliases, mip uploads and depth twins like a compute SRV.
    pub fn prepare_input(&self, resource: This) -> Option<()> {
        let texture = crate::resource::host_resource(resource)?;
        let aliased = crate::resource::alias_of(resource)
            .is_some_and(|source| crate::texture::alias(self.0, resource, source));
        if !aliased && crate::texture::title_written(texture) {
            crate::texture::upload_from(self.0, resource, 0);
        }
        self.0.twin_use(resource, false, false);
        Some(())
    }

    /// Access flushes any pending host barriers before the provider runs.
    pub fn commands(&self) -> &ID3D12GraphicsCommandList {
        &self.0.list
    }
}

/// The producer recorded its output on the host's command list.
pub fn output_written(resource: This) {
    crate::texture::host_written(resource);
}

/// Settle submitted title work before releasing a provider's private GPU resources.
pub fn finish_submitted() {
    crate::queue::before_sync();
    crate::host::settle_for_fence();
}

/// What a host library that generates frames between the title's presents
/// (AMD's frame generation, `victory-hle` `fidelityfx`) is asked by the
/// window's presenter: the swap chain, made by it for the window, and a call
/// right before each present of the title's.
pub struct FrameGeneration {
    /// A swap chain for `hwnd` (the window's handle as a number) with the
    /// description `desc`, presenting through `queue`; `None`: the presenter
    /// makes its own as without frame generation.
    pub swap_chain: fn(
        hwnd: isize,
        desc: &windows::Win32::Graphics::Dxgi::DXGI_SWAP_CHAIN_DESC1,
        queue: &windows::Win32::Graphics::Direct3D12::ID3D12CommandQueue,
    ) -> Option<windows::Win32::Graphics::Dxgi::IDXGISwapChain3>,
    /// Right before the title's frame is presented on `swap_chain` (one the
    /// library made), `width` by `height` in `format`.
    pub before_present: fn(
        swap_chain: &windows::Win32::Graphics::Dxgi::IDXGISwapChain3,
        width: u32,
        height: u32,
        format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
    ),
}

static FRAME_GENERATION: std::sync::OnceLock<FrameGeneration> = std::sync::OnceLock::new();

/// Registers the library that generates frames ([`FrameGeneration`]); once,
/// before the first present.
pub fn set_frame_generation(hooks: FrameGeneration) {
    let _ = FRAME_GENERATION.set(hooks);
}

static GENERATED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The library of [`FrameGeneration`] made one frame of its own (shown
/// between two of the title's); counted for the window's caption.
pub fn frame_generated() {
    GENERATED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// Frames [`frame_generated`] counted since the start.
pub(crate) fn frames_generated() -> u64 {
    GENERATED.load(std::sync::atomic::Ordering::Relaxed)
}

/// The registered [`FrameGeneration`], if any.
pub(crate) fn frame_generation() -> Option<&'static FrameGeneration> {
    FRAME_GENERATION.get()
}

/// Runs `f` with the host list behind the title list `list` (open for
/// recording); `None` without one. What `f` binds (descriptor heaps, root
/// signatures, pipeline) is replaced before the list's next draw or
/// dispatch.
pub fn record<R>(list: This, f: impl FnOnce(&Recording<'_>) -> R) -> Option<R> {
    let list = crate::list::thin::for_external(list)?;
    let mut out = None;
    crate::list::with_state(list, |host, state| {
        out = Some(f(&Recording(host)));
        state.external_compute();
    });
    out
}
