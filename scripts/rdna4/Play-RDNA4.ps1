param(

    [Parameter(Mandatory = $true, HelpMessage = "Path of YOUR OWN dumped copy of the title's executable (game_scarlett_master.exe)")][string]$Game,

    [ValidateSet("SeriesS1440","SeriesS4K","SeriesS1080","FsrQuality","FsrBalanced","FsrPerformance","Native1440","Baseline1080")][string]$Profile="SeriesS1440",

    [ValidateSet("release","diag")][string]$Build="release"

)

# VIctory RDNA-4 fork launcher (see README). Profiles:

#   SeriesS1440 (default)  Series S profile, 2560x1440 output, PC FSR 4 from 1706x960, 2x frame generation

#   SeriesS4K              Series S profile, 3840x2160 output (renders 2560x1440)

#   SeriesS1080            Series S profile at its native 1080p output

#   FsrQuality / FsrBalanced / FsrPerformance   Series X profile, PC FSR 4 to 3840x2160

#   Native1440 / Baseline1080                   Series X profile without PC FSR

$ErrorActionPreference="Stop"
$PSDefaultParameterValues["Out-File:Encoding"]="utf8"
if (Get-Process victory -ErrorAction SilentlyContinue) { throw "A game run is already active. Close it before starting another profile." }
Set-Location (Resolve-Path (Join-Path $PSScriptRoot "..\.."))

if (-not (Test-Path -LiteralPath $Game)) { Write-Host "No game executable at $Game. Point -Game at your own dumped copy."; exit 1 }

$Exe = Join-Path (Get-Location) ("target\" + $Build + "\victory.exe")

if (-not (Test-Path $Exe)) { Write-Host "No $Exe. Build it first (see README)."; exit 1 }

$LogDir = Join-Path $PSScriptRoot "logs"; New-Item -ItemType Directory -Force $LogDir | Out-Null

# Clear any inherited VICTORY_* vars (same as play.ps1)
$paths = 'VICTORY_CONFIG', 'VICTORY_GAME_DIR', 'VICTORY_CACHE_DIR', 'VICTORY_DATA_DIR', 'VICTORY_FIDELITYFX_DIR'
$inherited = @(Get-ChildItem Env:VICTORY_* -ErrorAction SilentlyContinue | Where-Object { $_.Name -notin $paths })
foreach ($entry in $inherited) { Remove-Item "Env:$($entry.Name)" }

# --- play.ps1 defaults (non-safe) ---
$env:RUST_LOG='info'
$env:VICTORY_TEXTURE_NO_WAIT = '1'
$env:VICTORY_RELAY = '2'
$env:VICTORY_WIDE_BACK = '1'
$env:VICTORY_CARD_REHASH_RUNS = '1'
$env:VICTORY_JOIN_COPIES = '1'
$env:VICTORY_INDIRECT_WINDOW = '1'
$env:VICTORY_RELAY_COPY = '1'
# CARD_STEPS=2 (again, 2026-11-29 2:10 PM, exe built 2:09 PM): constant-buffer fills and title
# buffer copies that read what flights in the air write are done on the card instead of waiting
# for those flights. Faster than '0', but on its own it brought one-frame "stretched / giant
# object" glitches (and garbage shadow polygons), by day AND by night.
# CAUSE (fixed in source, crates\victory-gpu\src\host.rs: title_ahead, title_ahead_frame,
# title_ahead_wait): the game rewrites per-object data in its own graphics memory a fraction of a
# frame after it records the draws that read it, and the card reads that memory where it is when
# it runs them. With card steps nothing held the game back, the card fell up to two frames
# behind, and those draws read the NEXT frame's data. Now the game's submit waits while the card
# is too many of its submissions behind: at most a fifth of a frame's submissions
# (TITLE_AHEAD_FRAME, about 8 by day, 12 by night), never more than TITLE_AHEAD (16), never under 4.
# (The GPU-side drain from the 12:41 AM build stays on; it was not the cure.)
# Measured with the pop watch (frames with 40+ 16x16 blocks unlike both neighbours; flagged frames
# looked at), deck (bench) scene, runs switching the bound every 20 s unless noted:
#   no bound, night        138 in 11631 frames (11.9 per 1000)       ~47 ms/frame
#   bound 32, night         78 in 5569                                ~46 ms
#   bound 16, night          0 in 5559; and 0 in 18090 (15 min fixed, world start included)
#   no bound, day           21 in 6061 (3.5 per 1000)                 ~41 ms
#   bound 16, day           28 in 2942 (too loose by day: fewer submissions per frame)
#   bound 8, day             0 in 2987                                ~45 ms
#   THIS setting, day        0 in ~6800 frames of still picture, world start included  ~45 ms (22 fps)
#   '0' (the old setting)    0 in 5124                                ~58 ms (17 fps)
# Real play (driving, city, club; T8): see the report; heavy city scenes ~73 ms with the bound
# against ~63 ms without.
# Back to the old behaviour: VICTORY_CARD_STEPS='0' AND VICTORY_TITLE_AHEAD='0' (set here, the
# bound would still hold the game back with '0').
# The bound alone off (to compare, NOT for play): VICTORY_TITLE_AHEAD='0'.
$env:VICTORY_CARD_STEPS = '2'
$env:VICTORY_TITLE_AHEAD = '16'
$env:VICTORY_TITLE_AHEAD_FRAME = '0.2'
# MULTI-SECOND FREEZES (2026-11-29 5:36 PM, release exe built then): frames of 150-700 ms for
# 5-15 s while the camera turns or the player moves into new streets.
# CAUSE (measured, diag runs cs-D1, cs-AB1, cs-W1): while the title streams, its runtime changes
# memory mappings hundreds of times a frame. The thread that lands the card's work copies the
# ocean's height maps back into title memory every frame (crates\victory-gpu\src\texback.rs) and
# took the BLOCKING mapping lock for it: 50-350 ms per copy instead of ~0.1 ms. Every landing
# behind it, every fence the title waits for and every submission waiting on a landing stood
# with it (card 11-28 % busy, 3-8 fps). The threads that record lists waited on the same lock
# (up to 76 ms at a time).
# TEXBACK_LATER=1: a read-back that cannot take the lock at once goes to a thread of its own
# (victory-texback) and nothing waits for it; a list being recorded does not wait for the lock
# either. Only while the mapping is being changed, the title's CPU may see the ocean a frame or
# two late (boats' buoyancy). Back to the old behaviour: '0'.
# Measured, A/B by 20 s in one run each:
#   camera pans, day->night (cs-AB1): seconds with the card under 40 % busy 8 of 135 without
#     both fixes, 0 of 134 with both; relay read-backs 7.9 -> 0.9 ms a frame (worst single
#     call 266 ms -> handed off); storm phases ~84-98 ms/frame without, ~63 ms with.
#   walking through town (cs-W1): 56.9 -> 56.0 ms/frame mean (17.56 -> 17.86 fps), p90 66.2 ->
#     64.5 ms; seconds with the relay blocked 15 of 248 -> 1 of 237 (a phase boundary).
#   camera pans, this exe's code (cs-F1, milder streaming): 51.3 -> 50.4 ms/frame (19.48 ->
#     19.83 fps); seconds with the card under 40 % busy 3 of 256 -> 1 of 231.
#   Older logs (T9 real play, M1/M2/D1 scripted): the blocked windows were 4-26 % of the time;
#     at the surrounding frame rate that is +4 to +10 % fps there.
# Not this: a second kind of stall where the title itself stops submitting when the card is at
# its memory budget (14.4 of 14.5 GB, "new memory waited for"), seen once in cs-AB1.
$env:VICTORY_TEXBACK_LATER = '1'
# CARD_STEPS_FILL=1: the title copies a few hundred bytes of constants from its CPU ring into
# the same GPU buffer every frame and draws with them in the same list. With last frame's copy
# still in flight, that draw's constants could not be filled, nor done on the card ("a copy at
# its place in a list writes what it reads"), so the submission waited for every flight to land:
# the path by which the freeze above reached the submitting thread (all 25 such refusals in
# cs-D1). Now such a fill reads the copy's source: the same bytes the card's copy puts there,
# exactly what it read without flights in the air (~8 fills a frame). Back to the old: '0'.
$env:VICTORY_CARD_STEPS_FILL = '1'
$env:VICTORY_MAP_THREADS = '1'
# Page-mapping copies (CopyPageMappings) map runs of adjacent pages as one view (xmem.rs map_alias).
# Series S walk 2026-11-30, SS2 vs PR1: map/unmap calls -40%, fps median 28.3 -> 31.6, p10 23.7 -> 28.7,
# worst 1 s 19.4 -> 26.4, texture waits 3.0 -> 1.8 s, 0 mapping failures. '0' = page by page.
$env:VICTORY_ALIAS_RUNS = '0'
$env:VICTORY_TITLE_PRIORITIES = '0'
# CARD_AWAKE MEASURED 2026-11-30 (VICTORY_CARD_AWAKE=turns, idle deck scene, 24 samples each): on 47.1 ms
# a frame, off 53.0 ms -- the driver lowers clocks in the gaps between submissions. Keep '1'.
# VICTORY_CARD_AWAKE_GROUPS=4 (heavier filler): 46.3 ms, within noise of 1 group; left at the default.
$env:VICTORY_CARD_AWAKE = '1'
# SHOW_AFTER=1 (as scripts\play.ps1): a slot that gets a texture new to it shows the neutral
# texture (grey, FULL alpha) until the submission with that texture's upload has run.
# Off, the slot shows the new host texture at once while its levels are still unfilled
# (zeros, alpha 0): alpha-tested trees, bushes and props are discarded for those frames and
# vanish, then reappear when the upload lands (the "ghosting"). SHOW_NEW_LATER (default on)
# covers a different case (slots made "at once" from a draw's table, against page faults),
# not this one. Set to '0' to go back.
$env:VICTORY_SHOW_AFTER = '1'
$env:VICTORY_THIN = '1'
# Threads that translate the title's command lists (VICTORY_THIN), NOT shaders. Shader/pipeline
# compiles use their own 16 workers (VICTORY_PIPELINE_WORKERS, default 2/3 of the cores, max 16).
# 16, not 24 (unmeasured, an A/B candidate): the Ryzen 9 9950X has 16 cores / 32 threads. The log
# (FsrBalanced-20261128-182246) shows 310-430 ms of list translation per 42-48 ms frame, i.e. 7-9
# threads busy at a time, so 16 still leaves about twice the headroom, while 24 workers put a
# second worker on the SMT sibling of cores that also run the submitting thread, the relay and
# the title's own threads. The submitting thread is the wall (it "worked" 41.5 of 42.5 ms).
# Back to '24' if "list calls translated ... left in the middle" rises above 0 or frames get longer.
$env:VICTORY_THIN_THREADS = '16'
# The submitting thread gets one physical core (both SMT threads) to itself; everything else of
# the process runs on the other 15 cores. NEEDS THE REBUILD: before the change in
# crates\victory-gpu\src\cores.rs this switch did nothing on a CPU whose cores are all alike
# (9950X), harmlessly. Check the log for "the submitting thread has a core of its own ... on=true".
# Trade-off: the title's and our helper threads lose 2 of 32 logical processors. Unmeasured on
# this PC; set to '0' if frames get longer.
$env:VICTORY_LANE_CORE = '1'
# JOIN_PARTS MEASURED 2026-11-30 (VICTORY_AB=20,VICTORY_JOIN_PARTS, idle deck scene, 8-9 phases each):
# '1' 43.5 ms mean / 42.8 median / 51.0 p90, '8' 44.7 / 44.2 / 49.5. '1' is ~1.2 ms faster on average
# but its slowest frames were a little slower; unverified while walking, so left at '8'.
$env:VICTORY_JOIN_PARTS = '8'
$env:VICTORY_UPLOAD_AHEAD = '1'
# --- CPU-side frame savings ---
# FILL_TITLE=2: a small fill (<=64 KB) skips the settle wait when no shader write landed in its
# page in the last 600 frames. Measured 88.8 vs 100.5 ms/frame (fills-ab3) — saves ~12 ms/frame.
# Risk: a constant buffer read one flight stale (acceptable for non-shader-written pages).
# FILL_TITLE affects CPU fills of constants/upload memory, not shadow maps (render targets).
# '1' is NOT the safer mode: it skips the wait in more cases than '2' (also pages the title
# wrote since they were taken). The safe A/B for the shadow flashing is '0' (always wait);
# if shadows stop flashing with '0', per-frame constants (cascade matrices) are read stale.
# MEASURED 2026-11-29 22:06 (VICTORY_AB=20,VICTORY_FILL_TITLE with the pop watch, 6000 frames, deck
# scene): '2' had FEWER flicker events than '0' (blips in 104 vs 131 frames per 3000, 216 vs 331
# stepped blocks) and the same frame times (~45 ms). So '2' is not the cause of shadow flicker.
$env:VICTORY_FILL_TITLE = '2'
# PLACED_ORDER=1: a submission refused because a copy at its place writes what its fills read is
# cut behind that copy instead of waiting. Reduces submission stalls.
$env:VICTORY_PLACED_ORDER = '1'
# INDIRECT_BATCH=2: batch indirect executions (mesh draws, dispatches) between argument-change
# points. Dispatches that run side by side (tile classes, up to 92 at a time) no longer each
# get their own clamp-wait-dispatch cycle. Measured 84.6 → 75.3 ms/frame (batch=1), further
# with batch=2 as dispatch waits are deferred until the title's own barriers.
$env:VICTORY_INDIRECT_BATCH = '2'
# INDIRECT_REST=0: an indirect record that does not fit in what is left of its list's budget
# takes nothing (instead of the whole rest), so the records after it still draw. With the
# default, one garbage record empties every later draw of its list, and which record that is
# changes frame to frame: objects and shadow casters vanish and come back (docs\findings.md,
# "Outdoor flicker"). The frame log line counts refused records.
$env:VICTORY_INDIRECT_REST = '0'

# --- LIGHTING (estimate mode 0.8 = play.ps1 default, tests whether black sand is ambient darkness) ---
# 2026-11-30: 0.8 -> 1.0 and MOST 1.75 -> 2.0 (Series S play test AMB1: darker interiors and models better, play-tested OK).
$env:VICTORY_AMBIENT = '1.0'
# WHY A CHARACTER IS TOO BRIGHT UNDER BUILDINGS: with the RT builder off the title's rays hit
# nothing, so its probes see open sky everywhere, including under overhangs. The stand-in
# (crates/victory-gpu/src/ambient.rs) only RAISES light: written = max(leftover, estimate), the
# leftover capped at MOST x estimate. Its only occlusion is the crease shade below. So shadowed
# spots keep up to MOST x the screen-average light. Two knobs pull that down:
#
# Crease shade, format '<strength>,<radius in metres>' (NOT mode,factor; strength 0 = off).
# Screen-space AO from depth: scales the estimate AND the leftover's cap by how enclosed a pixel is.
#   0,0.6     off: stable interiors/reflections, but nothing darkens under overhangs.
#   0.3,0.6   the old default: darkened/shifted interiors and reflections as the camera moved.
#   0.15,1.2  middle ground (now): half the old strength, so the view-dependent shifting is
#             much milder, with a wider radius so walls/eaves within ~1 m of the character count.
#             Overhangs several metres up are still beyond any screen-space radius; raising the
#             radius further costs GPU (12 taps, up to 128 px) and brings back halos at edges.
# If interiors start pulsing again, go to '0.1,1.2'; back to '0,0.6' to revert.
$env:VICTORY_AMBIENT_SHADE = '0.15,1.2'
# Cap sky-coloured air scattering indoors (0/unset: the title's own, a brown veil inside)
$env:VICTORY_AMBIENT_AIR = '2.0'
# Stale probe light may shine at most MOST x the estimate. This leftover is the unoccluded sky light
# and is what lights a character under a roof. 4x: bright patches indoors; 2.0x (previous): too
# bright under buildings; 1.5x: clipped too hard, flat/odd interiors. 1.75 sits between the two
# tested values: about 12% less light in shadowed spots, keeping most interior shape.
# Revert to '2.0' if interiors go flat again.
$env:VICTORY_AMBIENT_MOST = '2.0'
# NOTE: estimate mode runs the gather+air GPU passes (~2-3ms more GPU time vs constant:0.3)

# --- TEXTURE & WORLD LOADING ---
# VICTORY_TEXTURE_STORE set to '0' below (testing disabled cache)
$env:VICTORY_DSTORAGE_RETRIES = '3'
$env:VICTORY_PAGE_WRITES = 'guards'
$env:VICTORY_FULL_CARD_PASS = '1'
$env:VICTORY_CARD_ROOM_FOR_BUFFERS = '1'
# Wider look-back window so camera turns find textures already staged
# (100 tried 2026-11-30 for objects that vanish and come back: no visible difference.)
$env:VICTORY_TEXTURE_LOOK_MS = '400'
# KEEP_SHOWN=2: keep any texture of the same dimension showing during transitions (prevents tree/object ghosting)
# Caveat: "any of the same dimension" means a slot may briefly show an UNRELATED texture (another
# object's) until the new one is uploaded; wrong-colour flashes on foliage can come from this.
# '1' (default) keeps only the same kind of texture moved or resized. With SHOW_AFTER=1 above,
# slots not kept show the neutral grey (full alpha) instead of vanishing.
# Set to '1': log FsrBalanced-20261128-175328 shows 134,552 "other" rewrites (a slot written with a
# different texture of the same dimension) all kept showing the OLD, unrelated texture under '2'
# (212,689 kept = 77,777 moved + 360 resized + 134,552 other) - the likely grass/foliage flicker.
# Back to '2' if trees ghost again.
$env:VICTORY_KEEP_SHOWN = '1'
# Staging budget: removed STAGE_MB override, automatic budget now respects memory pressure
# (256 MB for 16 GB card, reduced to 64 MB under pressure, 16 MB when critical)
# STAGE_MS: time limit per pass
# (50 tried 2026-11-30: no visible difference.)
$env:VICTORY_TEXTURE_STAGE_MS = '30'
# Disable catchup mode — was giving 5x staging budget (3840MB!) causing frame hitches
$env:VICTORY_TEXTURE_CATCHUP = '0'
# Longer early texture pass (pre-bake capacity)
$env:VICTORY_EARLY_TEXTURES_MS = '500'
# Character bake budget — default 1500ms bakes nothing if textures aren't loaded yet
$env:VICTORY_BAKE_TEXTURES_MS = '6000'
# Keep old texture copy much longer — prevents eviction cycling on trees.
# 12s is long enough that a camera pan and return finds the old texture still alive.
# 2026-11-30: 12000 -> 30000 to use spare VRAM (13.4 of a 14.8 GB budget in use), capped by ROOM_PERCENT below.
$env:VICTORY_TEXTURE_AWAY_MS = '30000'
# Reduce render target reservation (3GB->1.5GB, frees VRAM for textures)
$env:VICTORY_CARD_ROOM_FOR_TARGETS_MB = '1536'
# Mip cap: left unset so Victory's adaptive default applies — 2048 below 97 %
# of the VRAM budget (full sharpness on the 16 GB RX 9060 XT), 1024 only from
# 97 % as a safety net. A fixed '2048' would remove that fallback. Cleared
# explicitly so an older '1024' from this PowerShell window does not linger.
Remove-Item Env:VICTORY_TEXTURE_MAX -ErrorAction SilentlyContinue
# Give textures 97% of VRAM budget (max allowed)
# 2026-11-30: 97 -> 93: keep about 1 GB under the OS budget (headroom for the OS).
$env:VICTORY_TEXTURE_ROOM_PERCENT = '93'
# held_only ON (default) — only uploads viewed mip levels (1.2-1.6GB vs 6.3GB all)
# TEXTURE_FILL ON (default) — safe with held_only since it only reads mapped levels
# Texture store OFF — testing whether disabling 4GB RAM cache reduces memory pressure
$env:VICTORY_TEXTURE_STORE = '0'

# Safety net: throttle uploads when VRAM critically low instead of OOM
$env:VICTORY_RESIDENCY = '1'
# Pre-allocate GPU heap blocks (default 12). 16 keeps enough ripe blocks for the first world
# frames without tying up 512 MB of VRAM in empties (24 * 64 MB = 1.5 GB vs 16 * 64 MB = 1 GB).
$env:VICTORY_RIPE_BLOCKS = '16'

# --- RENDERER PORT PATCHES ---
$env:VICTORY_PORT_CONSTANTS = '1'
# ('0', every slot compared every frame, tried 2026-11-30: objects still vanished and fps fell: kept '1'.)
$env:VICTORY_PORT_DESCRIPTORS = '1'
# 2026-11-30 test for objects vanishing: ~140 view records a frame are written by stores the port
# does not patch (title+0x18849c and one outside the title); the fallback found them up to ~1 s late.
# EVERY=1/CHECK=512: ask every frame and read more pages (cost ~1-3 fps). Remove both lines to undo.
# (EVERY=1/CHECK=512 tried 2026-11-30: 7.5 ms a frame, objects still vanished: removed.)
$env:VICTORY_PORT_CBV = '1'
$env:VICTORY_PORT_GUARD = '1'
$env:VICTORY_PORT_JOURNAL = '1'

# --- GPU MEMORY & BUFFERS ---
$env:VICTORY_CARD_BUFFERS_MIN_KB = '64'
$env:VICTORY_CARD_BUFFERS_MB = '1024'

# --- PIPELINE ---
# Logs (FsrBalanced-20261128-160357/161301): ~2,600 of ~2,630 host pipelines load from the library,
# all ~4,400 shader translations finish in the first minute, and in the world "being made" is 0
# almost every frame. The ~200-580 draws/frame "dropped without a host pipeline (0 being made)"
# are shaders the translator does not support yet (log: "shader does not translate"), not
# compile latency: no wait budget or thread count brings them back.
# WAIT_MS caps how long a frame stalls for a NEW pipeline (the first world frame, a new area).
# 100 ms gave ~74 ms frames whenever a few were compiling; 50 ms halves that hitch. A world draw
# that misses it shows up a frame or two later, and passes over the screen (lighting tables) keep
# their own 10 s budget (VICTORY_SCREEN_WAIT_MS).
$env:VICTORY_PIPELINE_WAIT_MS = '50'
$env:VICTORY_PIPELINE_BOOK = '1'
# Compiles a draw is waiting for run at normal priority, not lowest (at most half the workers).
# Set to '0' to keep every pipeline worker at the lowest priority, as before.
$env:VICTORY_PIPELINE_URGENT = '1'

# --- PARALLEL REFRESH ---
$env:VICTORY_WIDE_REFRESH = '1'
# Buffer uploads on separate copy queue (frees graphics queue bandwidth)
$env:VICTORY_UP_QUEUE = '1'
# Submit thread wastes 5.3% waiting on slow helper thread wakeups — spin briefly first
$env:VICTORY_WIDE_SPIN = '100'
# Move write-watch (GetWriteWatch) calls off the submit thread onto other threads
$env:VICTORY_ASK_SPREAD = '1'

# --- FRAME TARGET: uncapped, run as fast as possible ---
$env:VICTORY_FRAME_INTERVAL_MS = '0'
# Stop driver background shader recompilation stealing CPU
$env:VICTORY_D3D12_BACKGROUND = '0'
# Ambient light adaptation. Room changes (light around changing >5x) are still taken at once
# by the jump factor; the time constant only governs gradual change, such as panning the camera.
# 100 ms made the slow mean follow the view almost frame by frame (indirect light and the
# air's scattering cap pulsed as the camera turned); 400 ms holds it steadier while turning.
$env:VICTORY_AMBIENT_SETTLE = '400,5,2'
# Depth planes written by shaders (the title's tiled lighting classes) are now given to the
# plane before the draws that test them, mid-list. Set to 0 to revert to the old behaviour
# (given only at the list's close: the lighting tested last frame's classes).
# $env:VICTORY_PLANE_NOW = '0'

# 0x218 compute pipelines (native program passed as pieces): ON again (the code's default).
# With '0' the title was refused 2,000+ compute pipelines per run and silently went without
# them: whatever those passes write (candidates: culling/visibility lists, skinning or transform
# buffers, lighting tables) stays stale or zero. Suspects for the black models, the objects and
# bushes that vanish and return, and the stretched objects. The RDNA4 compiler crash on 29
# compute pipelines was a different thing and is fixed in the tree (PR #324).
# The one earlier run with it on (FsrBalanced-20261128-160357, 9 minutes) had no device loss; a
# pipeline whose program does not translate is dropped at its dispatch (counted in the frame
# line's "dropped ... without a host pipeline"), not crashed on. That run still logged 333
# "does not translate" errors with the OLD translator; grep the new log for "does not translate"
# and "0x218" to see how many are made/refused now.
# COST: this ADDS GPU work (passes that did not run before), so expect the same or slightly
# lower fps, not higher. It is here for correctness. To go back: uncomment the next line.
# PIPELINE_PIECES: removed — compute pipelines are ON (default).
# The FSPX parser now handles Constants, ResourceHeap and SamplerHeap root types
# (native.rs fix), so the 12 pipelines that were refused with "unknown root type"
# should now parse and run.
#
# BLACK SCREEN FIX (2026-11-28): a compute pipeline whose program does not translate used to be
# handed out anyway and its dispatches dropped, so the passes after it ran on what it never wrote:
# black frame behind the HUD, ~1,050 indirect records refused per frame. Captured frames showed:
# all pieces ON = black; untranslatable ones refused = grey unlit frame; PIECES=0 = lit frame.
# A bisection over the 954 compute programs a world frame binds found one more that translates
# but breaks the frame (a0a8a3a346f3e589, refused by the runtime itself; VICTORY_PIECES_WRONG=0
# makes it again). This list names that one and the 505 that do not translate yet, so they are
# refused at creation (the title goes without them, as with PIECES=0) and the frame is lit,
# while the 520 that translate still run. The runtime also learns the untranslatable ones by
# itself (pieces-refused.txt beside the pipeline library, from the second run of a build;
# VICTORY_PIECES_LEARN=0 turns that off). To go back: comment out the next line.
$env:VICTORY_PIECES_REFUSE = Join-Path $PSScriptRoot 'pieces-refuse.txt'
# BUT the frame with the remaining 520 translated compute programs running is still visibly
# broken (smears and black speckles on the character and walls), and a second bisection by
# pixels could not separate them reliably in the time available. Until those are found and
# fixed, compute pipelines from pieces are OFF here: frame-by-frame captures show the lit,
# correct frame this way (outputs: work\cap-pieces0). The black screen does not happen with it.
# To test the compute passes again: comment out the next line (the refuse list above then
# applies).
# RE-MEASURED 2026-11-29 22:33 (tree with ALIAS_CAST and the view-shape fix, refuse list on, scripted
# walking + camera turns, pop watch 130-480 s): pieces ON gave 484 frames with 40+ changed blocks
# (100.9 per 1000) against 7 (1.4 per 1000) with '0', blips in 2703 frames against 951, and black
# block corruption on the character in the captured frames; fps the same or lower (median 22.4 vs
# 23.0, worst second 2.8 fps). Black sand needs a SELECTIVE fix (the terrain bake programs alone),
# not all pieces on.
$env:VICTORY_PIPELINE_PIECES = '0'

# NEXT A/B for objects that vanish/return or stretch, if PIPELINE_PIECES alone does not cure it
# (left off so the two are not confounded; crates\victory-gpu\src\picked.rs):
# 37 of the title's compute programs store into buffers through views they pick from the heap by
# a computed index. Those writes are not declared, so they stay on the card, and the next refresh
# of that 64 KiB of the buffer puts the title's OLDER bytes back over them: GPU-written data
# (per-instance/culling/transform-like buffers) flips between new and stale from frame to frame.
# '1': such buffers are found and declared, so no refresh overwrites them while a flight may
# write them; '2': what was written also goes back to title memory.
# Cost: the card hashes 32 MB of buffers a frame in turn (VICTORY_PICKED_MB) plus the found ones,
# and a CPU step that reads a found buffer waits for the flight: expect some ms per frame.
# MEASURED 2026-11-28 (pop watch, diag build, walking/turning on the pier; "big" = a frame with
# 40+ of 16x16 blocks unlike both neighbours, i.e. an object stretched over the camera):
#   separate runs pop1/pop2:   off 65 big frames in 98 s, '1' 26 in 88 s
#   one run, phases A/B by 6 s (FsrBalanced-pop3-20261128-221130.log):
#     PICKED 0 + INDIRECT_BATCH 2: 24.9 big per 1000 frames, median frame 42.1 ms
#     PICKED 1 + INDIRECT_BATCH 2:  4.3 big per 1000 frames, median frame 43.2 ms
#     PICKED 0/1 + INDIRECT_BATCH 1: 6.9 / 10.4 per 1000,     median frame 50 ms
#   Correction (2026-11-29, runs of 3000-7000 frames): those short-run differences were not the
#   stretching's cause; that was CARD_STEPS (see above). Kept on because it is right for shader
#   writes through picked views (refreshes no longer put older bytes over them), at about 1 ms per
#   frame. It finds one buffer (24 MB) written this way. Back to off: comment out the next line.
$env:VICTORY_PICKED_WRITES = '1'

# --- SYSTEM RAM (the hidden limit on this PC) ---
# Measured while the game ran: victory.exe 33 GB private on 31.3 GB of RAM, 22 GB resident (about
# 11 GB paged out), 3-4 GB free; "host memory pressure" is logged 90 s into the run and never
# clears. Under pressure the layer limits texture prefetch and lets staging buffers and window
# copies go after seconds, then makes, detiles and uploads them again (the frame line shows
# 40+ MB of textures uploaded PER FRAME): CPU time on the submitting thread, and late textures.
# 8.9 GB of that RAM is "shared with the card" (upload-type buffers), about two thirds of it
# copies of the title's windows (vertices, indices, constants outside buffers).
# WINDOWS_BAR_MB: up to this many MB of those window copies live in the card's own memory,
# written by the CPU through the resizable BAR (D3D12 GPU upload heaps): no copy in RAM, nothing
# to send up, and draws no longer read them over the bus (shadow.rs: card time of the lists 29 ->
# 26 ms, frame 36 -> 32 ms in a captured frame on the 7900 XTX). Only while the card is under
# 80 % of its budget, and silently not at all if the driver/OS offers no GPU upload heaps, so
# textures keep their room. Trade-off: up to 1 GB of VRAM that textures could otherwise fill late
# in a run. LEFT OFF, as an A/B to run on its own: it is unmeasured on this card and with
# today's switches, and if any of our passes READS such a window back on the CPU (a compare),
# that read crosses the bus and would slow the submitting thread instead. Try it alone, compare
# "that thread worked ... ms" and ms/frame in the log, and look for "card memory the CPU maps
# supported=true".
# MEASURED 2026-11-28 on this PC (RX 9060 XT, pieces off, 75 s at the pier each, diag build):
#   off:    22.8 fps mean, median frame 41.3 ms, PC RAM shared with the card 7714 MB, VRAM 11240 MB
#   1536:   23.7 fps mean, median frame 39.8 ms, PC RAM shared with the card 6580 MB, VRAM 12978 MB
# (+4% fps, -1.1 GB of PC RAM; "card memory the CPU maps supported=true"). The 99% frame time was
# worse in that one sample (80-100 ms against 64-69 ms), so 1024 keeps more VRAM for textures.
# Back to off: comment out the next line.
$env:VICTORY_WINDOWS_BAR_MB = '1024'

# ALIAS_CAST=1 (2026-11-29): the title packs light as R9G9B9E5 into R32_UINT textures with compute
# and samples it through R9G9B9E5 views placed at those textures. Such textures are now made with
# R9G9B9E5 among their castable formats, so the view IS the texture: no two-copy round trip per
# read. Measured (gpu-profiler, PLAY3): 0 alias copies (was 83-88 a frame), all 59 views shared,
# 0 misses, about -3.9 ms of card time a frame. Needs relaxed format casting (logged at start:
# "views placed in another format ... relaxed=true device10=true"). Back to the copies: '0'.
$env:VICTORY_ALIAS_CAST = '1'

# LEVELS_ON_DEMAND=1 TRIED 2026-11-30 (walking): VRAM in use 11.0 GB instead of ~14.1, but 10-11 fps
# (90-100 ms frames) against ~22: rejected. VICTORY_CARD_SHARED, VICTORY_UNIFIED and
# VICTORY_LIBRARY_STORE_LATER do not exist in this codebase (another fork's switches): setting them does
# nothing. PIPELINE_WAIT_MS stays 50 ('0' trades rare hitches for objects missing a frame or two).
# SWITCHES MEASURED 2026-11-30 and NOT adopted (idle deck scene, VICTORY_AB 20 s phases, 4-5 repeats
# each, phase-to-phase spread 1-3 ms): TABLES_LATE 47.9 vs 46.8 ms, SYNC_FINE 48.1 vs 46.8,
# JOIN_BARRIERS 47.7 vs 48.0, STORE_BESIDE 46.9 vs 48.0 -- all within noise. ASK_NORESET and
# COPY_BESIDE (walking A/B) added flicker frames: rejected. In the steady scene the card is ~87 % busy:
# CPU-side switches cannot raise fps there. GPU timing run (T1): per frame 69.7 ms of the title's
# lists, 9.9 ms refresh preludes, 7.1 ms compare (hash) passes, serialized.
# FSR Performance in the idle scene: 22.5 fps median vs 20.8 Balanced (+8 % for 28 % fewer pixels);
# kept Balanced for image quality.
# FSR Balanced vs Performance, MEASURED 2026-11-29 (same scripted walk + camera turns, 350 s each):
# Balanced median 23.0 fps (p10 15.7), Performance 22.7 (p10 17.8); the card ~80 % busy in both.
# The frame is not bound by pixel work: lower render resolution buys sharpness loss, not fps.
# Render at 1080p — patches game output settings (strongest GPU perf test)
$env:VICTORY_OUTPUT = '1920x1080'
$Console = 'series-x'
switch ($Profile) {
    # Series S profile (--console series-s): far less stutter while walking than Series X (2026-11-30, play-tested;
    # played SS2). Its own FidelityFX upscaling goes to the PC FSR 4 (fidelityfx\), at 2/3 scale: 1440p
    # output renders 1706x960. victory-loader resolution.rs resizes the Series S memory arenas for outputs
    # above 1080p (back buffer pool, graphics arenas/reservation to Series X sizes).
    'SeriesS1440' { $env:VICTORY_OUTPUT='2560x1440'; $script:Console='series-s' }
    'SeriesS4K' { $env:VICTORY_OUTPUT='3840x2160'; $script:Console='series-s' }
    'SeriesS1080' { Remove-Item Env:VICTORY_OUTPUT -ErrorAction SilentlyContinue; $script:Console='series-s' }
    'Native1440' { $env:VICTORY_OUTPUT='2560x1440'; $env:VICTORY_RENDER_SCALE='1.0' }
    'FsrQuality' { $env:VICTORY_FSR_4K='quality'; $env:VICTORY_OUTPUT='3840x2160' }
    'FsrBalanced' { $env:VICTORY_FSR_4K='balanced'; $env:VICTORY_OUTPUT='3840x2160' }
    'FsrPerformance' { $env:VICTORY_FSR_4K='performance'; $env:VICTORY_OUTPUT='3840x2160' }
}
$env:VICTORY_FIDELITYFX_DIR=Join-Path $PSScriptRoot 'fidelityfx'
# FSR frame generation (AMD FidelityFX SDK 2.4 DLL in fidelityfx\): one generated frame between
# each pair of the title's frames (2x; AMD's swap chain offers no 3x/4x). The window caption shows
# 'N fps real, M shown (K generated)'. ASYNC=1 runs generation on async compute: FG2 A/B (idle,
# FSR Quality) real-frame median off 56.8 / on 59.0 / on async 57.0 ms, shown ~35 fps vs ~17.6.
# Set VICTORY_FRAMEGEN = '0' to turn it off.
$env:VICTORY_FRAMEGEN = '1'
$env:VICTORY_FRAMEGEN_ASYNC = '1'
# Borderless fullscreen (the window covers its monitor; needed for AMD's driver frame generation, AFMF).
# Never press Alt+Enter in this game (2026-11-30: hard freeze with AFMF). '0' = normal window.
$env:VICTORY_BORDERLESS = '1'


# Launch with the profile's console (Series S for SeriesS*)
$log=Join-Path $LogDir ($Profile+"-"+(Get-Date -Format 'yyyyMMdd-HHmmss')+".log")
"Profile: $Profile" | Out-File -LiteralPath $log -Encoding utf8
Get-ChildItem Env:VICTORY_* | Sort-Object Name | Format-Table -AutoSize | Out-String -Width 220 | Out-File -LiteralPath $log -Append -Encoding utf8
$ErrorActionPreference="Continue"
if ($Warm) { & $Exe warm *>> $log } else { & $Exe run $Game --console $Console --execute *>> $log }
$runExit=$LASTEXITCODE
"Exit code: $runExit" | Out-File -LiteralPath $log -Append -Encoding utf8
exit $runExit
