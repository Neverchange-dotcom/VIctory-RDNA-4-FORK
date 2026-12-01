//! Textures shaders write that the title's own code then reads on the CPU.
//! On the console the CPU and the GPU share memory, so what a compute pass
//! stores into a texture is in title memory for the CPU to read. Here it stays
//! in the texture's host copy. The title's ocean is one: its wave passes write
//! a 256x256 height map (R32_FLOAT) and a displacement map (R32G32_FLOAT), and
//! its CPU code samples both, which is what boats float on; it read memory
//! nothing had written (run rw1, `VICTORY_READ_WATCH=1`: about 30 places in
//! the title read those two kinds), and boats sank.
//!
//! For textures of the kinds in `VICTORY_TEXTURE_BACK` (comma-separated
//! `<width>x<height>f<format>`; unset or `1`: the four water formats found by
//! the upstream trace; `0`: none), a list in which shaders write one copies it
//! into a read-back buffer of ours when it closes, and once the list has run
//! the texels are tiled into the texture's title memory in the console's
//! layout, as the console's GPU would have left them.
//!
//! shortcut: by kind, not by texture: textures of those kinds the title never
//! reads are copied back too (about a megabyte per such list). The copy shows
//! what the list's last write left; a title read in between sees the frame
//! before, as it would before the console's GPU has run.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use windows::Win32::Graphics::Direct3D12::*;

use crate::object::This;

/// The kinds copied back: (width, height, format).
fn kinds() -> &'static [(u64, u32, u32)] {
    static KINDS: OnceLock<Vec<(u64, u32, u32)>> = OnceLock::new();
    KINDS.get_or_init(|| {
        const DEFAULT: &str = "256x256f41,256x256f16,64x64f16,128x128f36";
        let list = match std::env::var("VICTORY_TEXTURE_BACK").as_deref() {
            Ok("1") | Err(_) => DEFAULT.to_owned(),
            Ok(spec) => spec.to_owned(),
        };
        let kinds: Vec<(u64, u32, u32)> = list
            .split(',')
            .filter_map(|k| {
                let (size, format) = k.trim().split_once('f')?;
                let (w, h) = size.split_once('x')?;
                Some((w.parse().ok()?, h.parse().ok()?, format.parse().ok()?))
            })
            .collect();
        if !kinds.is_empty() {
            tracing::info!(?kinds, "textures of these kinds that shaders write are copied back into title memory (VICTORY_TEXTURE_BACK)");
        }
        kinds
    })
}

/// Whether title texture `resource` is of a kind copied back.
pub(crate) fn wanted(resource: This) -> bool {
    let kinds = kinds();
    !kinds.is_empty()
        && crate::resource::texture_kind(resource).is_some_and(|k| kinds.contains(&k))
}

/// An outstanding write to a specific allocation. Mapping and resource
/// changes invalidate only the writes that could touch the replaced memory.
struct Ticket {
    owner: usize,
    at: usize,
    end: usize,
    valid: AtomicBool,
}

static TICKETS: Mutex<Vec<Weak<Ticket>>> = Mutex::new(Vec::new());
static TRACKING: AtomicBool = AtomicBool::new(false);

fn track(owner: usize, at: usize, end: usize) -> Arc<Ticket> {
    let ticket = Arc::new(Ticket { owner, at, end, valid: AtomicBool::new(true) });
    let mut tickets = TICKETS.lock().unwrap_or_else(|e| e.into_inner());
    tickets.retain(|weak| weak.strong_count() != 0);
    tickets.push(Arc::downgrade(&ticket));
    TRACKING.store(true, Ordering::Relaxed);
    ticket
}

fn invalidate(matches: impl Fn(&Ticket) -> bool) {
    if !TRACKING.load(Ordering::Relaxed) {
        return;
    }
    TICKETS.lock().unwrap_or_else(|e| e.into_inner()).retain(|weak| {
        let Some(ticket) = weak.upgrade() else { return false };
        if matches(&ticket) {
            ticket.valid.store(false, Ordering::Release);
        }
        true
    });
}

pub(crate) fn released(owner: usize) {
    invalidate(|ticket| ticket.owner == owner);
}

pub(crate) fn replaced(at: usize) {
    invalidate(|ticket| ticket.at == at);
}

pub(crate) fn remapped(at: usize, len: usize) {
    let end = at.saturating_add(len);
    invalidate(|ticket| at < ticket.end && ticket.at < end);
}

pub(crate) struct Target {
    pub(crate) copy: Arc<crate::resource::HostTexture>,
    layout: victory_formats::texture::Layout,
    ticket: Arc<Ticket>,
}

impl Target {
    pub(crate) fn new(resource: This) -> Option<Self> {
        // Keep the host copy independently of the title's resource lifetime.
        let copy = crate::resource::host_copy(resource)?;
        #[cfg(feature = "diagnostics")]
        let asked = std::time::Instant::now();
        // With [`later_on`] not while the runtime changes a mapping (or waits
        // to): this is a thread that records lists, with the list's steps
        // held, and it waited up to 76 ms here while the title streamed (run
        // cs-W1). The next draw of the list that writes the texture asks
        // again; if none can, this list's read-back is left out and the title
        // keeps the one before.
        let _mapping = if later_on() {
            let Some(reading) = crate::watch::title_memory_reading_now() else {
                LATER_STATS[5].fetch_add(1, Ordering::Relaxed);
                return None;
            };
            reading
        } else {
            crate::watch::title_memory_reading()
        };
        #[cfg(feature = "diagnostics")]
        {
            let us = asked.elapsed().as_micros() as u64;
            TARGET_WAITS[0].fetch_add(1, Ordering::Relaxed);
            TARGET_WAITS[1].fetch_add(us, Ordering::Relaxed);
            TARGET_WAITS[2].fetch_max(us, Ordering::Relaxed);
        }
        let (layout, at, size) = crate::resource::title_texture(resource)?;
        let end = at.checked_add(size).filter(|&end| at != 0 && end > at)?;
        let ticket = track(resource as usize, at, end);
        Some(Self { copy, layout, ticket })
    }

    pub(crate) fn owner(&self) -> usize { self.ticket.owner }
}

/// The readback resources and the allocation the pixels belong to.
pub(crate) struct Back {
    buffer: ID3D12Resource,
    /// The buffer's bytes, for [`SPARE`].
    size: u64,
    footprints: Vec<D3D12_PLACED_SUBRESOURCE_FOOTPRINT>,
    rows: Vec<u32>,
    mips: u32,
    layout: victory_formats::texture::Layout,
    ticket: Arc<Ticket>,
}

impl Back {
    pub(crate) fn range(&self) -> (usize, usize) {
        (self.ticket.at, self.ticket.end)
    }
}

/// Read-back buffers no list holds, with their sizes, for the next list that
/// copies a texture of the same kind back. Each list that wrote one made a
/// buffer at its close and let go of it at its reset: some 14 a frame of the
/// ocean's four kinds, made on the threads that translate lists and destroyed
/// (a kernel call each) by the thread that submits, where the lists are reset:
/// 4.5 % of that thread (sampled 2026-11-28).
static SPARE: Mutex<Vec<(u64, ID3D12Resource)>> = Mutex::new(Vec::new());
/// The most buffers kept (of some hundreds of KB each).
const SPARE_MOST: usize = 96;

impl Drop for Back {
    /// A `Back` goes when its list is reset, which is after the list's last
    /// submission has run: the card is done with the buffer.
    fn drop(&mut self) {
        let mut spare = SPARE.lock().unwrap_or_else(|e| e.into_inner());
        if spare.len() < SPARE_MOST {
            spare.push((self.size, self.buffer.clone()));
        }
    }
}

/// A read-back buffer of `size` bytes: one kept ([`SPARE`]) or a new one.
fn buffer_of(host: &crate::host::Host, size: u64) -> Option<ID3D12Resource> {
    let kept = {
        let mut spare = SPARE.lock().unwrap_or_else(|e| e.into_inner());
        spare.iter().rposition(|(s, _)| *s == size).map(|at| spare.swap_remove(at).1)
    };
    kept.or_else(|| host.read_back_buffer(size))
}

/// Records a host copy from a texture already in COPY_SOURCE.
pub(crate) fn record(list: &ID3D12GraphicsCommandList, target: Target) -> Option<Back> {
    if !target.ticket.valid.load(Ordering::Acquire) {
        return None;
    }
    let host = crate::host::host()?;
    let texture = &target.copy.texture;
    // SAFETY: a live texture kept through the command list's state tracking.
    let desc = unsafe { texture.GetDesc() };
    let mips = u32::from(desc.MipLevels.max(1));
    let subresources = mips * u32::from(desc.DepthOrArraySize.max(1));
    let n = subresources as usize;
    let mut footprints = vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); n];
    let mut rows = vec![0u32; n];
    let mut total = 0u64;
    // SAFETY: out arrays of `n` entries.
    unsafe {
        host.device.GetCopyableFootprints(
            &desc,
            0,
            subresources,
            0,
            Some(footprints.as_mut_ptr()),
            Some(rows.as_mut_ptr()),
            None,
            Some(&mut total),
        )
    };
    // The last footprint's advertised extent can omit row-end padding.
    // The tiler reads a pitched slice, so the mapped buffer must include it.
    for (footprint, &rows) in footprints.iter().zip(&rows) {
        let format = footprint.Footprint;
        let pitched = u64::from(format.RowPitch)
            .checked_mul(u64::from(rows))?
            .checked_mul(u64::from(format.Depth))?;
        total = total.max(footprint.Offset.checked_add(pitched)?);
    }
    let buffer = buffer_of(host, total)?;
    for (i, footprint) in footprints.iter().enumerate() {
        let to = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: a borrowed pointer the location never releases.
            pResource: unsafe { std::mem::transmute_copy(&buffer) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: *footprint },
        };
        let from = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: as above.
            pResource: unsafe { std::mem::transmute_copy(texture) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: i as u32 },
        };
        // SAFETY: an open list; the texture is in the copy-source state.
        unsafe { list.CopyTextureRegion(&to, 0, 0, 0, &from, None) };
    }
    Some(Back { buffer, size: total, footprints, rows, mips, layout: target.layout, ticket: target.ticket })
}

/// Whether a read-back that would wait for a change of title memory's mapping
/// is left to a thread of its own ([`land_soon`]) instead of holding up the
/// thread that lands flights (`VICTORY_TEXBACK_LATER=1`; off: it waits, as
/// before; with `VICTORY_AB` in diagnostics builds, on and off while the
/// title runs).
///
/// Why: [`land`] reads and writes title memory in place, so it takes
/// [`crate::watch::title_memory_reading`], which waits while the runtime
/// changes a mapping, or waits to. While the camera turns the title streams,
/// and the runtime changed mappings hundreds of times a frame (texture
/// refreshes that found a change under way, run cs-D1: 13 a frame standing,
/// 100 to 420 a frame turning): the read-backs, done by the thread that lands
/// flights, took 20-85 ms a frame instead of 1-2, single ones 50-350 ms. Every
/// landing behind them waited, with the fences the title waits for and the
/// submissions that wait for landings: the card 14-33 % busy, 3.6-8 fps for
/// seconds (the "multi-second stalls").
///
/// What it changes: only a read-back that could not take the mapping at once,
/// or one behind such: the title may then be told the card is done before its
/// texels are in its memory, and read the read-back before (a frame older
/// ocean). A newer read-back of the same allocation replaces one that waits.
pub(crate) fn later_on() -> bool {
    // (`VICTORY_CS_FIX` among the switches of `VICTORY_AB`: this and
    // `VICTORY_CARD_STEPS_FILL` together.)
    #[cfg(feature = "diagnostics")]
    if let Some(on) = crate::ab::pick("VICTORY_TEXBACK_LATER").or_else(|| crate::ab::pick("VICTORY_CS_FIX")) {
        return on;
    }
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_TEXBACK_LATER").is_some_and(|v| v == "1"))
}

/// The read-backs left for later, oldest first, each with when it was left,
/// and whether the thread of them is landing one now.
struct Later {
    queue: std::collections::VecDeque<(std::time::Instant, Back)>,
    busy: bool,
}

static LATER: Mutex<Later> = Mutex::new(Later { queue: std::collections::VecDeque::new(), busy: false });
static LATER_MOVED: std::sync::Condvar = std::sync::Condvar::new();

/// Since the last frame-rate line: read-backs landed at once, left for later,
/// landed later, replaced by a newer one while they waited, the microseconds
/// the longest of them waited, and textures a list was not given a read-back
/// of at a write because the mapping was being changed ([`Target::new`]).
static LATER_STATS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

/// Once the list has run: lands `back` now if title memory's mapping can be
/// had at once and no read-back left for later is waiting or being landed
/// (they land in order), else leaves it to the thread of later read-backs
/// ([`later_on`]).
pub(crate) fn land_soon(back: Back) {
    if !later_on() {
        land(&back);
        return;
    }
    let mut later = LATER.lock().unwrap_or_else(|e| e.into_inner());
    if later.queue.is_empty()
        && !later.busy
        && let Some(reading) = crate::watch::title_memory_reading_now()
    {
        land_reading(&back, reading);
        LATER_STATS[0].fetch_add(1, Ordering::Relaxed);
        return;
    }
    let (at, end) = back.range();
    let before = later.queue.len();
    later.queue.retain(|(_, b)| b.range() != (at, end));
    LATER_STATS[3].fetch_add((before - later.queue.len()) as u64, Ordering::Relaxed);
    later.queue.push_back((std::time::Instant::now(), back));
    drop(later);
    LATER_STATS[1].fetch_add(1, Ordering::Relaxed);
    static THREAD: std::sync::Once = std::sync::Once::new();
    THREAD.call_once(|| {
        if let Err(e) = std::thread::Builder::new().name("victory-texback".into()).spawn(later_thread) {
            tracing::warn!(error = %e, "no thread for texture read-backs left for later: they wait for the mapping");
        }
    });
    LATER_MOVED.notify_one();
}

/// The thread of later read-backs: lands them in order, waiting for title
/// memory's mapping as [`land`] does; nothing waits for it.
fn later_thread() {
    loop {
        let (since, back) = {
            let mut later = LATER.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(item) = later.queue.pop_front() {
                    later.busy = true;
                    break item;
                }
                later = LATER_MOVED.wait(later).unwrap_or_else(|e| e.into_inner());
            }
        };
        land(&back);
        drop(back);
        LATER_STATS[2].fetch_add(1, Ordering::Relaxed);
        LATER_STATS[4].fetch_max(since.elapsed().as_micros() as u64, Ordering::Relaxed);
        LATER.lock().unwrap_or_else(|e| e.into_inner()).busy = false;
    }
}

/// Diagnostics: since the last frame-rate line, [`Target::new`]'s waits for
/// title memory's mapping (on the threads that record lists): how many,
/// microseconds in all, the longest.
#[cfg(feature = "diagnostics")]
static TARGET_WAITS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// For the frame-rate line ([`later_on`]).
pub(crate) fn later_line(frames: f64) {
    #[cfg(feature = "diagnostics")]
    {
        let w: Vec<u64> = TARGET_WAITS.iter().map(|s| s.swap(0, Ordering::Relaxed)).collect();
        if w[0] > 0 {
            tracing::info!(
                "texture read-backs asked for while lists are recorded, per frame: {:.2}, {:.2} ms waiting for title memory's \
                 mapping, the longest {:.1} ms",
                w[0] as f64 / frames,
                w[1] as f64 / 1e3 / frames,
                w[2] as f64 / 1e3,
            );
        }
    }
    let s: Vec<u64> = LATER_STATS.iter().map(|s| s.swap(0, Ordering::Relaxed)).collect();
    if s[1] + s[2] + s[5] == 0 && !later_on() {
        return;
    }
    let waiting = LATER.lock().unwrap_or_else(|e| e.into_inner()).queue.len();
    tracing::info!(
        "texture read-backs per frame (VICTORY_TEXBACK_LATER={}): {:.2} landed at once, {:.2} left for later (the mapping was \
         being changed), {:.2} landed later, {:.2} replaced by a newer one while they waited; {waiting} waiting; the longest wait \
         {:.1} ms; {:.2} writes of such textures while lists were recorded not given one then (the mapping was being changed)",
        u8::from(later_on()),
        s[0] as f64 / frames,
        s[1] as f64 / frames,
        s[2] as f64 / frames,
        s[3] as f64 / frames,
        s[4] as f64 / 1e3,
        s[5] as f64 / frames,
    );
}

/// Once the list has run, tile its texels back into the same title allocation.
pub(crate) fn land(back: &Back) {
    land_reading(back, crate::watch::title_memory_reading());
}

/// [`land`] with title memory's mapping held already.
fn land_reading(back: &Back, _mapping: crate::watch::Reading) {
    static COPIED: AtomicU64 = AtomicU64::new(0);
    static STALE: AtomicU64 = AtomicU64::new(0);
    let _ticket_guard = TICKETS.lock().unwrap_or_else(|e| e.into_inner());
    if !back.ticket.valid.load(Ordering::Acquire) {
        let skipped = STALE.fetch_add(1, Ordering::Relaxed) + 1;
        if skipped.is_power_of_two() {
            tracing::info!(skipped, "skipping texture readbacks whose title allocation changed");
        }
        return;
    }
    let (at, end) = back.range();
    let size = end - at;
    let mut tiled = vec![0u8; size];
    // Keep title bytes the subresources do not cover.
    if !crate::host::read_into(at as *const u8, &mut tiled) {
        return;
    }
    let mut data = std::ptr::null_mut();
    // SAFETY: our read-back buffer, written by the list that has run.
    unsafe {
        if back.buffer.Map(0, None, Some(&mut data)).is_err() || data.is_null() {
            return;
        }
    }
    for (i, (footprint, &rows)) in back.footprints.iter().zip(&back.rows).enumerate() {
        let (mip, slice) = (i as u32 % back.mips, i as u32 / back.mips);
        let f = footprint.Footprint;
        let pitch = f.RowPitch as usize;
        let len = pitch * rows as usize * f.Depth as usize;
        // SAFETY: the subresource's part of the mapped buffer.
        let linear = unsafe { std::slice::from_raw_parts(data.cast::<u8>().add(footprint.Offset as usize), len) };
        if let Err(e) = back.layout.tile(&mut tiled, mip, slice, linear, pitch, pitch * rows as usize) {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| tracing::warn!(?e, mip, slice, "a texture copied back could not be tiled"));
            // SAFETY: mapped above.
            unsafe { back.buffer.Unmap(0, None) };
            return;
        }
    }
    // SAFETY: mapped above.
    unsafe { back.buffer.Unmap(0, None) };
    crate::host::copy_mapped(at as *mut u8, tiled.as_ptr(), size, true);
    let copied = COPIED.fetch_add(1, Ordering::Relaxed) + 1;
    if copied == 1 || copied.is_multiple_of(128) {
        tracing::info!(copied, bytes = size, "texture readback landed");
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_readbacks_for_changed_allocations_are_invalidated() {
        let first = track(91, 0x1000, 0x2000);
        let next = track(92, 0x2000, 0x3000);
        let far = track(93, 0x4000, 0x5000);

        remapped(0x0f00, 0x200);
        assert!(!first.valid.load(Ordering::Acquire));
        assert!(next.valid.load(Ordering::Acquire));
        replaced(0x2000);
        assert!(!next.valid.load(Ordering::Acquire));
        assert!(far.valid.load(Ordering::Acquire));

        released(93);
        assert!(!far.valid.load(Ordering::Acquire));
        assert!(track(94, 0x2000, 0x3000).valid.load(Ordering::Acquire));
    }
}
