# Butuca's Build

*A line of the VIctory compatibility layer.*

Runs an Xbox Series title's own code natively on Windows, on an **NVIDIA RTX** card, from files **you** supply. A loader
maps the title's x86-64 image, console calls are answered by Windows ones, console D3D12.X goes to the host's D3D12, and
console shaders are recompiled to DXIL. Written in Rust.

> **No game is in this repository, nor any part of one.** It is of use only with a copy you obtained lawfully. It offers, links to
> and helps with no other, and does not endorse piracy. Not affiliated with or endorsed by any game developer, publisher,
> console or graphics card maker. Read [LEGAL.md](LEGAL.md) and [docs/asset-policy.md](docs/asset-policy.md).

## Where it stands (1 December 2026)

**The goal is 60 fps at p95 (16.7 ms), without frame generation, with nothing missing from the picture. It is not met: 41 fps now.**

Ryzen 7 9800X3D, 32 GB, RTX 4070 SUPER 12 GB, Windows 11. Series S profile, DLSS Performance, 60 fps cap, no frame generation.
One street scene standing still for 110 s, 4,573 frames, the profile-guided build with the launcher's defaults
(run `safe3-1201-1632`). Moving through the city is not measured yet.

| | |
|---|---|
| Frame time, median | **24.2 ms** (41.3 fps) |
| Frame time, 95 % / 99 % / worst | 34.9 / 39.1 / 104.0 ms |
| Frame rate, 5 s windows | 38 to 45 fps |
| Draws a frame | some 4,200 |
| Card busy / PCIe in / out (`nvidia-smi dmon`) | 90 % / 7.8 / 3.1 GB/s |
| RAM in use / private / committed | 17.6 / 8.5 / 19.3 GB |
| Card memory | 8.0 GB, and 2.7 GB of PC memory it maps |
| Start of an unchanged build: shaders | 0.6 s (34 s after a change of the translator) |

### Where the time goes

Parts of the frame switched off in one run (`f60cel-1201-0115`, an earlier build in a later window, so its levels do not compare
with the table above; only the differences do):

| | Median | 95 % | 99 % |
|---|---|---|---|
| As it is | 20.3 ms | 25.4 ms | 29.8 ms |
| No work on the card | 18.6 ms | 21.4 ms | 25.1 ms |
| None of the draws recorded or run | 14.7 ms | 17.7 ms | 19.5 ms |

Without the draws the frame holds the 60 Hz clock (16.7 ms median, 17.1 at 95 %). So the gap to 60 is the draw path: our list
threads, the submitting thread and the card, about 1.9 us of frame a draw. 60 fps needs some 2,000 draws fewer, or a draw at about
half its cost.

### The flicker

Meshes, hair and plants went missing for a frame, 10 to 12 times in 108 s. **The cause was found on 1 December:** our threads
translate a list while the title still records, and read its descriptors then. The title may write descriptors until it submits the
list, and 79 lists a second were made with another draw's. Now the descriptors read are looked at again at the submission, and the
lists that changed (two a frame) are translated anew (`VICTORY_THIN_VERIFY`; 24.3 ms at the median against 22.9, two runs of the same kind of build).

| Plants missing, 6,480 video frames a run | |
|---|---|
| Before | 15 frames in 12 moments |
| With it, four runs | 0, 0, 0 and **1** frame |

Almost gone, not proven gone. A second flicker, of the early fences, is open, and they are off for it: with
`VICTORY_EARLY_SIGNAL` and the switches tried with it the frame is faster (29.6 ms at p95 against 35.1 in a pair of runs), and
437 of 6,480 frames miss something. How the fault was searched for is the worked example of
[docs/render/10-tools-and-debugging.md](docs/render/10-tools-and-debugging.md).

### What else is open

Series X at 3440x1440 runs at some 21 fps (`pan6-1201-1801`: 47.1 ms median, 77.9 at 95 %, builds of the same evening).
Frame generation shows twice the frames only while the game has the focus (`pan5-1201-1757`). The title's ray tracing is off; an estimate of indirect light stands in. Some 150 draws a frame are left out (passes known to be
slow or wrong here). `VICTORY_WC_NO_BACK` ended the one run it was last tried in.

## Playing

1. Have **your own, lawfully obtained** copy in a folder outside this one, and name it in `VICTORY_GAME_DIR`, or in a `local.cmd`
   beside the launcher: `if not defined VICTORY_GAME_DIR set "VICTORY_GAME_DIR=<folder>"`.
2. Build (below).
3. Start [`Launcher.cmd`](Launcher.cmd): a panel with tabs for picture, performance, controls, experimental and diagnostics (presets, a dot on each default,
   the last choices kept), which starts `Play-VIctory.cmd` with what you picked (amber notes mark what is not proven). Or start
   [`Play-VIctory.cmd`](Play-VIctory.cmd) itself. It sets every default, preloads shaders only if the translator, its settings,
   the driver or the exe's path changed, and runs `target\release\victory.exe`.

What is known of your copy of the title (places in its image, programs that need care, a format's tables) is not in this
repository. It is read from a folder of yours, `VICTORY_TITLE_DIR` ([docs/architecture.md](docs/architecture.md)); without it the title
does not get into the world (its compressed textures cannot be read), and the launcher stops and says so. The folder is made from
your own copy and is not handed out.

**F1** settings, **F3** stats. `VICTORY_CACHE_DIR` and `VICTORY_DATA_DIR` say where caches and saves go.

## Building the exe

Windows 11 x64, [Rust](https://rustup.rs) (the toolchain is pinned), Visual Studio Build Tools with "Desktop development with C++".

```powershell
git clone https://github.com/lennix1337/butucas-build
cd butucas-build
.\Get-NVIDIA-DLSS.cmd                                   # NVIDIA's run-time files, once
$env:VICTORY_DLSS_SDK = 'C:\path\to\the\DLSS\SDK'       # or put it in third_party\dlss
cargo build --release --locked -p victory               # target\release\victory.exe
```

Without the DLSS SDK the build works, but the title falls back to its own upscaler and dies some 50 s in.

| Build | Command | For |
|---|---|---|
| Release | `cargo build --release --locked -p victory` | playing |
| Player's (profile-guided) | `bash scripts/pgo.sh train`, play a while, then `bash scripts/pgo.sh use`; copy `victory.exe` and `victory.pdb` from `$PGO/use/release` to `target\release` | playing, the fastest; what is measured above |
| Quick | `cargo build --locked --profile quick -p victory --features ab` | trying a change, live switches with `VICTORY_AB` |
| Diagnostics | `cargo build --locked --profile diag -p victory --features diagnostics` | timelines and captures: `Play-VIctory.cmd diag` |

## Documents

| | |
|---|---|
| [docs/render/](docs/render/README.md) | **how a frame is rendered**, thread by thread and byte by byte, in ten parts |
| [AGENTS.md](AGENTS.md) | the rules for working in this tree, for people and coding agents |
| [docs/tried.md](docs/tried.md) | every switch and idea with its verdict: read before proposing a change |
| [docs/findings.md](docs/findings.md) | the measurements, run by run |
| [docs/measuring.md](docs/measuring.md), [docs/replay.md](docs/replay.md) | measuring a run, replaying a frame |
| [docs/visual-fault.md](docs/visual-fault.md), [docs/errors.md](docs/errors.md) | a wrong picture, a warning |
| [docs/architecture.md](docs/architecture.md), [docs/field-notes.md](docs/field-notes.md) | the crates, threads and dead ends |

## Where it comes from

A line of its own over [VIctory](https://github.com/Marvisak/VIctory), [foxhound](https://github.com/readmet3xt-lab/foxhound),
[VIctory-NVIDIA](https://github.com/trustno1-coder/VIctory-NVIDIA), [VIctory-NVIDIA-RT](https://github.com/Kemerd/VIctory-NVIDIA-RT),
[cool_fox](https://github.com/codec-d/cool_fox) and others; their READMEs and credits are kept in
[docs/README-upstream.md](docs/README-upstream.md) and [NOTICE.md](NOTICE.md).

GPL-3.0-or-later, see [LICENSE](LICENSE).
