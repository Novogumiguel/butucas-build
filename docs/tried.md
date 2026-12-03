# What was tried, and the verdict (index, 2026-11-30)

One line a switch or idea. The numbers and the run names are in
[findings.md](findings.md): grep the name there before repeating one. All of it
is the RTX 4070 SUPER / Ryzen 9800X3D / 32 GB PC, the street save. "ms" is the
frame; a negative number is faster. A pair of runs is worth about +-1 ms, an
in-run A/B of 60 pairs +-0.1 ms. The PC's memory went from 6400 at 1:2 to 6200
at 1:1 on 30/11 at 20:28: frame levels before and after are not compared.

Add a line here for every switch measured, also for what failed. Branches whose
worktrees were removed, with what each tried and its verdict, are in
[archived-branches.md](archived-branches.md).

## Where it stands (gm5, 30/11 22:20, profile-guided release)

| | 27 to 29/11 | 30/11 afternoon (pgo30c) | 30/11 night (gm5) |
|---|---|---|---|
| p50 / p95 / p99 ms | 31 to 34 / - / - | 21.6 / 34.0 / 41.7 | 19.0 / 28.8 / 37.5 |
| RAM in use / private | 15 to 17.5 GB / - | 18.5 / 12.0 GB | 14.1 / 8.3 GB |
| Commit | 22 to 24 GB | 23.3 GB | 18.5 GB |
| PC memory the card maps | 5.6 to 6 GB | 4.7 GB | 2.0 GB |

gm5 had four freezes over 250 ms (0.35 to 0.88 s): three with the disk's
streaming requests standing, one not attributed.

The title itself, with none of our draws, is 16.5 mean / 15.0 p50 ms on this
PC (ng1), so 60 fps needs nearly all of the layer's cost gone, or less work
asked of the title.

## What holds the frame

- The card: 13.7 ms of the title's commands, some 2 ms of ours (compares 1.36), 4.7 ms idle in gaps. Bound by serial work (waits for idle 46 % of the front end, shader throughput 12.7 %, 105 W of 220): no pass stands out.
- `victory-submit`: 11 to 15 ms of CPU a frame; its cycle is near the card's. Each group takes 2.4 ms to prepare and 2.05 to run (ntm2).
- CPU: 63 % of cycles wait for memory (pmc2). The list threads are 85 to 95 ms of CPU a frame over six threads, 62 % of it in `State::tables`.
- Slopes: 1 ms of card 0.11 to 0.36 ms of frame, submit 0.24 to 0.6, list threads' CPU 0.02 to 0.03 (the last ones depend on which stage holds the frame).

## On in the launchers (gained)

| Switch | Gain |
|---|---|
| `COMPARE_HOT` | -2.7 |
| `LOD_SCALE=0.5` (the title's own LOD distance) | -2.95, p95 -7.6: the largest |
| `AWAKE_REST` | -1.4 |
| `EARLY_SIGNAL` (with `PAIRED_LANES=0`) | -1.35; **off since 1/12: meshes vanish for a frame (see findings, 1/12)** |
| `MARKS`, `PLACED_BEHIND` (with `EARLY_SIGNAL`) | -0.90, -0.50; **`MARKS` off since 1/12 (the rest of the vanishing)** |
| `RECORD_BEHIND`, `SENDS_BEHIND` | -0.8, -0.6 |
| `LIST_HIGH` | -0.64 |
| `LIST_HOLDS`, `TABLE_ENTRY_ONCE`, `TABLE_NAMED` | -0.6, -0.6, -0.4 |
| `CLEAN_FAST`, `JOIN_FLAT`, `UNDER_SPREAD` | submit -0.5 to -0.6 each |
| `DECLARE_LEARNED` | -0.6 |
| `JOIN_QUEUES`, `JOIN_READS`, `TABLE_LEAN` | -0.77, -0.39, -0.21 |
| `PRESENT_BEHIND` | -0.53 in es3; mixed in others |
| `INPLACE=0` | 29.8 -> 28.1 |
| `SECTION_MB=16` | fewer freezes of mapping; gain not proven |
| `SUBMIT_HIGH` | -0.39 to 0 |
| `FILL_BATCH` | -0.28 mean, p90 -0.67 (one run) |
| `SCRATCH_BAR_MB=1024` | 3.1 GB less PC memory |
| `BAR_POOL` | 0.85 GB less commit, 0.0 ms |
| `BAR_BLOCK_MB=8`, `COPY_BLOCK_MB=8` (2/12) | holes 1,583 to 1,042-1,173 MB, commit -0.4 GB, card -0.3 GB, RAM -0.1 GB, no freeze (mb0, mbk8) |
| mimalloc, profile-guided release | -0.3 each |
| `SPARE_LOW`, library files written once, `lazy::others_held` for running threads alone | the mini freezes and the freezes of 1 to 9 s |
| allocators shared by lists, host code out of RAM, send memory let go | RAM -4 GB (no switch to turn off but `LISTS_PER_ALLOCATOR`) |
| `CBV_SNAPSHOTS`, `LAND_NEWER`, `INDEX_HEAP_SPANS` | correctness and p99; flat in p50 |
| `THIN_VERIFY` (on since 1/12) | correctness, costs +1.4 ms: 0 vanishings in 4,546 frames, ferns absent 0 of 6,480, 24.3 p50 / 35.2 p95 (vf3), against 10 and 22.9 / 33.2 without (pt0). Descriptor records read at translation are read again at the submission; 79 lists a second were translated with others |

## Off: measured flat or worse (do not repeat without a new reason)

**Draws and tables:** `NATIVE_DRAW` M1 +1 (nd2), with constants and kept views in card memory p50 -0.5 but mean flat (nk7); again 30/11 night with the shared allocators: mean 21.1 and 21.3 on, 20.1 off, p95 31 to 32 on, 28 off (gq0, gq1, gq1b). `TABLES_FAST`, `TABLE_MEMO`, `TABLE_REST`, `LISTED_ONE`, `LISTED_LEAN`, `HOLD_LATE`, `REST_LEAN`, `DESCRIPTOR_FAST`, `ROOT_SRV_FAST`, `BIND_PIPELINE_MEMO`, `LT_VIEW_CACHE`, `LT_FIRST_USE_MEMO`, `LT_RETIRE_COARSE`, `LIST_FEWER` (+3.4 to +4.4), `LIST_MORE`.

**Taken out of the tree 1/12 (patch `<data dir>\patches\flicker-probes-1201.patch`):** `THIN_AFTER=1` (a recording translated only once submitted): 0 vanishings in 4,536 frames, 25.4 ms p50 against 22 to 23 (ta1); it did not mend the added flicker (ta2: 437 of 6,480 absent); replaced by `THIN_VERIFY`, which keeps the early translation. `SEND_ONCE` (a page whole at its first refresh of a frame, with `WC_NO_BACK`): 90 in 2,900 frames and the plants gone (so1); with the owed pages sent at the frame's end 9 in 2,885, as `WC_NO_BACK` alone, for 25 MB a frame more over the bus (so2); not a fix. `ROUND_INSIDE` (copy the ranges between copies on the card): nothing to do, no ask crosses the end of a buffer (crw2, crw3) and the big copies are windows of ours (als1: 17 in 108 s, no gain). The probes `THIN_LOOKED`, `PRESENT_HOLD`, `CROSS_WATCH`, `KEPT_WHERE` and the `DIP_*` ones went with them.

**Measured 1/12, evening (PresentMon):** `SCREEN_SWAP` on (display p95 31.3 to 26.5); `EARLY_SIGNAL`, `SUBMIT_FRAMES` 2 and 3 nothing once the flip is direct (the card is the wall); the `NULL_*` bounds of the card are in findings.

**Measured 3/12, off, replay only (claude/native-passes):** `LOOP_LANE_EXIT=1` (a compute loop whose wave has no live lane leaves instead of spinning to the 4,096 guard; one program of 1,293 changes, c4183d3c 0.46 to under 0.05 ms, frame -0.46 ms in the replay, pictures equal outside the run noise); `=2` (14 programs, -0.48 ms, the 13 others under 0.02 ms). Findings, 3/12.

**Measured 1/12, off, not in the launchers yet:** `PLACED_FORWARD` with `RESULTS_RING`: p95 31.2 to 25.0 in g5fwd with `EARLY_SIGNAL` and `MARKS` on; without them p90 -0.4 and -0.5. `LATE_WAIT_LISTS=1024` breaks the picture.

**The submitting thread:** `FRONT_AHEAD` (+0.3 to +0.6), `FRONT_JOINT` (+2.15), `ASK_*`, `STALE_LEAN`, `STEPS_WALK`, `WRITES_FRONT`, `REFRESH_PIECES`, `GROUP_PASS`, `PLAN_ONCE`, `FILLS_BESIDE`, `WRITES_BESIDE` (+0.48), `STALE_BESIDE`, `UNDER_SERIAL`, `UNDER_CHUNK`, `WIDE_*` ways to fork and join, `LANE_CORE`, `HELPER_TOP`, `HELPERS_HIGH` (p95 +2.8), `TITLE_HIGH`, `LIST_AWAY`, `TITLE_WIDE`, `TITLE_RECORD_WIDE`, `FENCE_NOW` (crashes), `SUBMIT_FRAMES=2`, `SUBMIT_PIPELINE` (dropped three times), `JOIN_MORE`, `ASYNC_COMPUTE` (+0.6 to +0.7), `COMPARE_LATE` (-0.01), `TELL_EXACT` and `TELL_EXACT_ASIDE` (2/12, branch `claude/gpu-relay`, not run: they move some 0.45 ms of a landing's bookkeeping behind the tell, which is `TELL_FIRST` again; `ASIDE` holds descriptor slots up to 64 flights longer, the road to dropped draws; thrown away by review. The title's own fence wait is a polling loop (field-notes); measure how much of the frame it is before any work on it).

**The card:** `BARRIER_PRECISE`, `BARRIER_ELIDE` (5 % of the waits can go, 19 % at most), `BATCH_PAST_WAITS`, `BATCH_PAST_TEXTURES`, `COPY_EXACT`, `COPY_BATCH`, `STEPS_JOIN_READS`, `HAIR_SHADOW=half`, wave sizes, fused multiply-adds, `RDNA_FLOAT`, `NV_FLOAT`, series-S profile, smaller GI, `RENDER_SCALE=0.5`, `SHADER_UNIFORM_CB` 1 and 2, `BVH_FAST_MEM` for raster work, `ASYNC_COMPUTE` (+1.7 card), the title settings particle shadows, soft shadows, vehicle LOD bias and decal quality (nothing), merged ExecuteIndirect (no fixed cost to save) (2/12 night, findings).

**Not measured (3/12, branch `claude/issue-3`):** `STUCK_WAIT_MS` lets the oldest wait of the line go when nothing meets it and no present forces it (public issue 3, a hang of 30 s in the first story intro). Off; a diagnostic line (`E-GPU-QUEUE-BEHIND-LINE-STUCK`) is always on. Whether it is the cause of the player's crash is a hypothesis: see findings, 3/12.

**Memory:** `WINDOW_HOLDER`, `WINDOW_RETIRE`, `ROOT_CBV_BOUND` (no fewer bytes), `COPY_POOL_APART`, `COPY_POOL_MB`, `PORT_POOL`, `CARD_BUDGET_MB=6800` (frame 22 -> 72 ms), `CARD_ROOM_FOR_TARGETS_MB=1400`, allocators made anew at a reset, 64 KiB pages, `WC_IN_VRAM`, idle host lists let go (they cost 0.2 MB each), texture block holes (13 %), `TEXTURE_PAGES_TRIM` and `TEXTURE_PAGES_WATCH` (2/12, branch `claude/mem-tex`, not run: `VirtualUnlock` of the title's pages behind uploaded textures leaves commit as it was, our texture hash reads the pages of every sampled texture again every 8th frame, and dirty pages go to the pagefile; thrown away by review).

**Paging and the machine:** `GUARD_HOT`, `MEM_64K_PAGES`. The hypervisor stays (the owner's decision).
- `NATIVE_RING` (`VICTORY_NATIVE_RING=1` oracle only, `=2` stage 2): the title's R2 constant chunks followed by hooks at their three refills and the recycle, so the watch is told by the title's allocator instead of by guards. Frame gain 0 (in-run A/B, PresentMon: GPU busy +0.01 ms, frame -0.03 ms, both within +-0.33). Off; do not repeat unless the card stops being the wall. Census: R2 is about 2.4 ms of title-thread time a frame (protect 0.47, unguard 0.74, about 110 faults of 11 us); title faults 316 to 228 a frame. Replay: R2 read over the bus +1.4 ms on the card; as a copy source +0.2 ms card and 0.6 ms copy queue. Oracle covers 99.1 % of the writes in taken chunks (100 % with the tail node); lists reach one thread's chunks only (visible part, about 8 % of the bytes). Stage 2 A/B (nm-ab1, quick+ab, 24 phases of 6 s): GPU busy +0.01 ms, frame -0.03 ms, GPU time p95 -0.23 ms, all inside +-0.9; the card is the wall. The judge, with its trip on, gives the ring up in the load on a difference at +0x60 of the lowest allocation of a fresh chunk (traced statically, not run: the title keeps command records of 124 bytes in its own stream and patches link pointers into the slots at +0x60, +0x68 and +0x70 after the list is closed; the judge now ignores a word that became a pointer into the chunk area, from zero or from another such pointer; untested in the game).

## Unsound or refused

- `COMPARE_RARE`: a write found up to three frames late (-0.48 mean). Out of the launchers.
- `STORE_MARKS`: programs mark the 64 KiB pieces they write so the compares read only those. In-run -0.57 mean, p95 -2.5 (sm1). Its check said about 100 changed pieces a frame without a mark (sm3), but that check was wrong: it read bit 1 of the compare's result as "missed", and bit 1 is a bit of the piece's hash (half of all changed pieces). The real miss rate is not measured. Branch `claude/gpu-marks` (2/12) has the corrected check and the repair of `store-marks-2`; its review (2/12) holds it back: a registry test fails (new error ids), the check hides misses near our own copies, the A/B compares two arms that both carry the marks, and the ceiling is small (compares are 1.74 ms of the card, about half can be skipped: 0.4 to 0.7 ms). Parked.
- `TELL_EARLY`: lights flicker. `PAIRED_LANES=1`: foliage and hair vanish. `LEVELS_ON_DEMAND=1` and `FRAME_INTERVAL_MS=0`: dark interiors.
- `SWEEP_ASIDE`, `PLACED_EXACT`, `BATCH_PAST_WAITS` flipped together from the start: the title's hang watchdog in loading (agt1; which of the three is not known).

## Not possible on this PC

- The frame recorder (`VICTORY_RECORD`) is refused: it wants 1 to 10.6 GB beside the running title. `VICTORY_RECORD_STREAM=1` (2/12, compiled and tested on a made-up frame only, not yet run in the title) keeps page hashes instead of copies. A frame for `victory replay` needs more memory or a recorder that writes its baselines out.
- 60 fps from the layer alone: see the title's floor above.
