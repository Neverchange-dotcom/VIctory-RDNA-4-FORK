# VIctory RDNA-4 Fork

**Run your own copy of an Xbox Series title natively on Windows, tuned for AMD Radeon RX 9000 (RDNA 4) cards.**
Pick your profile: **Series S** for smoothness, **Series X** for detail, both with **AMD FSR 4** and **2x frame generation**.

`#VIctory` `#RDNA4` `#Radeon` `#RX9060XT` `#RX9070XT` `#FSR4` `#FrameGeneration` `#DirectX12` `#XboxSeries` `#Compatibility` `#Rust`

> **This repository contains no game files, code or assets.** You must own the game and use **your own dump** of it.
> This project is not affiliated with or endorsed by the game's developer or publisher, by Microsoft, or by AMD.

---

## What this fork adds

Built on [VIctory](https://github.com/Marvisak/VIctory) and the AMD forks before it (credits below). Changes in this fork:

| Area | Change |
|---|---|
| **Series S at 1440p / 4K** | Series S normally outputs 1080p. The loader now resizes its memory pools for 1440p/4K output (back buffer pool, graphics arenas, reservation size), so Series S can run at higher output resolutions. |
| **PC FSR 4 on Series S** | The title's own upscaler calls go to AMD's PC FSR 4 (the console's FSR 4 build only allows a 1080p output). |
| **2x frame generation** | AMD FidelityFX frame generation (SDK 2.4), with async compute. The window title shows `N fps real, M shown (K generated)`. |
| **Shader compiler crash fixed** | AMD's shader compiler crashed on a compute shader that queries a buffer's size and then reads that buffer; that work was skipped every frame, which made foliage flicker. The translator now gives the size query its own handle (`VICTORY_SIZE_HANDLE`, on by default). |
| **Texture re-checks** | Textures that the title fills through another address are re-checked every 120 frames instead of being dropped after five looks (`VICTORY_RECHECK_SHARED`). |
| **Borderless fullscreen** | `VICTORY_BORDERLESS=1`: the window covers its monitor. |
| **Memory and lighting tuning** | Textures kept 30 s after leaving view within a 93 % VRAM budget cap; brighter indirect-light stand-in for interiors; ALIAS_CAST views; a fix for a placed-view memory leak that grew to tens of GB over long sessions. |
| **Launcher with profiles** | `scripts\rdna4\Play-RDNA4.ps1` with Series S / Series X profiles (below). |

## Pick a profile

| Profile | Console profile | Output | Render (FSR 4 input) | Measured real fps | Shown fps (2x FG) | Picture |
|---|---|---|---|---|---|---|
| **`SeriesS1440`** (default) | Series S | 2560×1440 | 1706×960 | ~25 (20–33) | ~45–55, peaks ~70 | Smoothest |
| `SeriesS4K` | Series S | 3840×2160 | 2560×1440 | ~19 | ~36 | Sharper, Series S detail |
| `SeriesS1080` | Series S | 1920×1080 | 1280×720 | | | Softest |
| `FsrQuality` | Series X | 3840×2160 | 2560×1440 | ~15–17 | ~28–35 | Most detail |
| `FsrBalanced` / `FsrPerformance` | Series X | 3840×2160 | 2258×1270 / 1920×1080 | | | |

Figures are from the test PC below, playing in the open world. Series X has more detailed models, shadows and textures; Series S streams less, which is why it stutters far less while moving and turning.

## The test PC

| | |
|---|---|
| GPU | AMD Radeon RX 9060 XT, 16 GB (RDNA 4) |
| CPU | AMD Ryzen 9 9950X (16 cores / 32 threads) |
| RAM | 32 GB |
| Storage | NVMe SSD |
| OS | Windows 11 (build 26200) |
| Driver | AMD Software: Adrenalin Edition (driver 32.0.21045.29003); AFMF off |
| Windows setting | Memory integrity (Core isolation) off. Optional; it was off while measuring |

## Requirements

- Windows 10/11 x64, a CPU with AVX2, 32 GB of RAM (the layer uses about 30 GB at times)
- A Direct3D 12 GPU with Shader Model 6.6 and mesh shaders (tested on RDNA 4)
- [Rust](https://rustup.rs) (the toolchain is pinned in `rust-toolchain.toml`) and the Visual Studio 2022 Build Tools (MSVC, Windows SDK)
- **Your own legally obtained copy of the game, dumped from your own console**
- AMD's signed FidelityFX DLLs (free, from AMD's SDK; see step 3)

## Build and play

```powershell
# 1. Get the source
git clone https://github.com/Neverchange-dotcom/VIctory-RDNA-4-FORK
cd VIctory-RDNA-4-FORK

# 2. Configure: copy the example and set the paths to YOUR game copy (outside this folder)
copy victory.example.toml victory.toml

# 3. AMD FidelityFX: download from AMD's FidelityFX SDK v2.4.0
#    https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/tree/v2.4.0/Kits/FidelityFX/signedbin
#    and put these two files in scripts\rdna4\fidelityfx\ :
#      amd_fidelityfx_upscaler_dx12.dll
#      amd_fidelityfx_framegeneration_dx12.dll

# 4. Build
cargo build --locked --release -p victory

# 5. First time (and after a driver or build update): pre-build every pipeline so looking around does not stall
.\scripts\rdna4\Play-RDNA4.ps1 -Game "<path to your dump>\game_scarlett_master.exe" -Warm

# 6. Play (Series S 1440p by default)
.\scripts\rdna4\Play-RDNA4.ps1 -Game "<path to your dump>\game_scarlett_master.exe"
.\scripts\rdna4\Play-RDNA4.ps1 -Game "<path>" -Profile SeriesS4K
.\scripts\rdna4\Play-RDNA4.ps1 -Game "<path>" -Profile FsrQuality      # Series X, 4K FSR 4 Quality
```

Logs go to `scripts\rdna4\logs\`. The `-Warm` step only needs the title's pipeline book, which a normal run writes, so play once, then warm.

Every setting the launcher uses is in `scripts\rdna4\Play-RDNA4.ps1`, with a comment explaining it and what was measured. Every `VICTORY_*` switch is also documented where the code reads it.

**Turning things off:** frame generation `VICTORY_FRAMEGEN = '0'`; borderless `VICTORY_BORDERLESS = '0'`; the shader fix `VICTORY_SIZE_HANDLE=0`.

## Known issues

- **Objects pop in or briefly vanish** when you approach them, then come back. The title streams the detailed model later than on console. The layer's own pickup was ruled out as the cause; it is the title's streaming.
- **Reflections** (metal, wet floors, windows) and some interior lighting need the title's ray tracing. Turning it on (`VICTORY_BVH_BUILDER=1`) roughly halves the frame rate, so it is off; a stand-in estimate lights interiors instead.
- **Do not press Alt+Enter.** Use the borderless mode. AMD's driver frame generation (AFMF) does not stack on the in-game frame generation, so 3x/4x is not available.
- 2x is the maximum frame generation AMD's SDK offers.
- `VICTORY_ALIAS_RUNS=1` (fewer page-mapping calls, smoother turning) is **off**: it caused blocky white ground textures in play.

## Credits and contributors

A tree of other people's work with more on top; the full history is kept and every commit keeps its author.

- **[Neverchange-dotcom](https://github.com/Neverchange-dotcom)**: this RDNA 4 fork (Series S at 1440p/4K, PC FSR 4 and frame generation on Series S, the shader crash fix, texture re-checks, borderless mode, the profile launcher and the tuning measured on an RX 9060 XT).

- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and contributors: the loader, runtime services, Direct3D 12 back end and shader recompiler.
- **[fxceless/victory-fork](https://github.com/fxceless/victory-fork)**: the fork this line started from.
- **[Belobug/VIctory-Belobug-AMD](https://github.com/Belobug/VIctory-Belobug-AMD)**: the ambient light stand-in, pipeline workers, renderer ports.
- **[avatarmanz/VIctory-7900XTX](https://github.com/avatarmanz/VIctory-7900XTX)**: RX 7900 XTX work, the profile/launcher layout this fork extends.
- **[DexNom/VIctory](https://github.com/DexNom/VIctory)**: ray-tracing fixes, sparse textures, the PC FidelityFX bridge.
- **[trustno1-coder/VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA)**: the NVIDIA counterpart of this fork.
- [FQY55kai/ZJOU-VICTORY](https://github.com/FQY55kai/ZJOU-VICTORY), [myokex/victory-amd](https://github.com/myokex/victory-amd), codec-d/cool_fox, Geckomacabre, cxy0072019-sketch, romainhedouin, Spexivus, joroyt, tightfall.
- Commit authors in this history: Marvis, beloooo, fxceless, Duff, gomeaw, feanorsun, 给伊莉雅补魔, Vyacheslav Venglovsky, Maraco91, marquezini, TG0000, Manuel Pérez, r4., quaternion, tedin7, ifBars, fuzeofficial, FIocker, Enzo Souza Duarte, loyodea, fever308, Noname0202, Lux-Designs, Luiz Neves, EatCodeSleep2, raffclar, adrianmjim, Yoshi-233, BastienRdz, AnoHunted, zocram4cc, spacede, sharan104 and others.
- AMD FidelityFX SDK (MIT) by AMD; its DLLs are not included and come from AMD.

Upstream's previous README, with the switch reference and its measurements: [docs/UPSTREAM-README.md](docs/UPSTREAM-README.md).

## License

GPL-3.0-or-later, as VIctory. See [LICENSE](LICENSE).
