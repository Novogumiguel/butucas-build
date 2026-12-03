# Archived branches (2/12)

The worktrees of these branches were removed on 2/12. None of them is in main.
Each one is kept as `refs/archive/<name>`, here and on origin. Bring one back
with `git fetch origin "refs/archive/*:refs/archive/*"`, then
`git worktree add <path> refs/archive/<name>`. Uncommitted work some of them
held is in `refs/worktree-backups/20261202-1250/<name>` (local only).

A verdict that says "in tried.md" or "in findings" has its numbers there. "Not
measured" means nobody ran it in the game: it is an idea with code, not a result.
Read [tried.md](tried.md) first; this file is the list of what the code was.

| Branch | What it tried | Verdict |
|---|---|---|
| `agent-a02a6872944f12e08` | Cut the sampler tail that compiled 338 stages every run: `VICTORY_SAMPLER_TAIL`, `VICTORY_SAMPLER_SUBRUN`, `VICTORY_PIPELINE_EXTRA_FREE_MB`. | Run fg1 (tail 512, subrun): 91 stages static, 90 pipelines made outside the library, against 338 at tail 256; no frame time given (in findings) |
| `agent-a02fc1f41e5a0252f` | `VICTORY_DSTORAGE_WORKERS` sets the DirectStorage worker count; `VICTORY_DSTORAGE_STATS` line gained submit-to-worker wait. | Compile-only, not measured; findings say the scene-start wait is the card-room test, not disk or upload. |
| `agent-a053ddaf77f7c9a22` | Made `VICTORY_ROOT_DEDUPE`, `VICTORY_MAPPED_CACHE` and `VICTORY_DESCRIPTOR_FAST` flip-safe under `VICTORY_AB`. | not measured; `DESCRIPTOR_FAST` is listed flat in tried.md (in tried.md) |
| `agent-a06eae82f9e54aa56` | `PIECES_FP16_HALF` reads one valid attribute as a row of low 16-bit halves; extra-stage refusals counted as mesh programs. | compiled, never run in the game; which half is right is unconfirmed, stays off (in findings) |
| `agent-a095b3818656ed6e7` | Frame rate getter reads the measured rate, not 1000, and timers keep a 1/240 s shortest step: `VICTORY_FRAME_DT_FIX`, `VICTORY_FRAME_INTERVAL_MS`. | not measured |
| `agent-a098a9e61e0714500` | `VICTORY_WC_IN_VRAM` hands the title's write-combined memory out of a CPU-mapped card heap below 2^40, with `VICTORY_WC_IN_VRAM_PROBE`. | Probe showed the mapping is reachable; before a fix loading ran at 22 MB/s (wcv2-1); no frame gain measured (listed in tried.md). |
| `agent-a0a7888023e929bbf` | A plain probe of multi-record ExecuteIndirect per adapter: NVIDIA runs all records, the default AMD iGPU runs one. | diagnostic only, no frame effect |
| `agent-a1aa3441d8871687a` | `BARRIER_PRECISE` swaps the global unordered-access barrier for buffer barriers on the host copies the title names. | 0.0 to -0.06 ms, list CPU +1.0, none (in tried.md) |
| `agent-a2bc00048c9b1e1f6` | Clamp executions of several records or with a count buffer in the batched pass, and count list calls per frame: `VICTORY_INDIRECT_BATCH_RUNS`, `VICTORY_BARRIER_TEST`. | `INDIRECT_BATCH_RUNS` changes nothing for the title; `BARRIER_TEST` is diagnostic only, wrong pictures (in findings) |
| `agent-a3262a2fb13919d7b` | `VICTORY_INDIRECT_BATCH_RUNS` clamps multi-record or counted indirect executions in the batched pass. | not measured |
| `agent-a3e5bf7aef47d49b6` | Gave windows card room like buffers (`VICTORY_WINDOWS_ROOM`), plus `REFRESH_HOT_FIRST`, `REFRESH_BIG_FIRST`, `SWEEP_SLOT_SHOWN` and `VICTORY_MOUSE` key caps. | never run in the game; needs an A/B against rxpci and the frame |
| `agent-a43a6b3205d0b41f7` | `VICTORY_MOUSE`: the prompt key caps become a function of the mouse flag (RMB, LMB, MOUSE). | prompt text only, no frame effect; in-world badges not covered |
| `agent-a528685bd9a578efe` | Named timing per card pass, one dispatch for the runs of a copy, half-rate and overlapped ambient passes, Sleep timing: `VICTORY_GPU_TIMING_LISTS`, `VICTORY_CARD_PASS_JOIN`, `VICTORY_AMBIENT_GATHER_HALF`, `VICTORY_AMBIENT_OVERLAP`, `VICTORY_SLEEP_WATCH`, `VICTORY_CARD_REHASH_RUNS`. | compiled, not run in the game; the list timing is used as a diagnostic, no frame effect; `CARD_PASS_JOIN` panicked in a run without both compare pipelines (in findings) |
| `agent-a56ca154b7650a85b` | Says once each console sampler flag the title sets; the host sampler has no form for them. | diagnostic only, no frame effect |
| `agent-a5b93750d51f22602` | Freeze catcher: card and memory snapshot with each freeze line, ring of slow driver calls; capture.sh takes the screen copy after the measure. | diagnostic only, no frame effect; compiled, not run; it found the two Present freezes came from the capture's own screen copy |
| `agent-a5e9986c1cd367e73` | `INDIRECT_BOUND_JOIN` keeps an indirect clamp batch open past title barriers; branch also carries `ROOT_DEDUPE`, `DESCRIPTOR_FAST`, `POOL_RELOCATE`, `OPEN_RUNS`, `SWEEP_SLOT_SHOWN` copied from main. | not measured; not run in the game (in findings) |
| `agent-a5ff55a9581843dd1` | Frame generation fixes: reset on a gap in tagged frames, constants logged, depth and motion size told to DLSS-G, planes untagged under HDR blends. No switch. | not measured |
| `agent-a60876be198e24cc3` | `VICTORY_REFRESH_HOT_FIRST` starts the refresh spans that copied most at their last refresh first. | not measured in game (in findings) |
| `agent-a6679764b13113251` | Lowered a 1024-thread LDS allocation compaction pass per host wave in the Wave64 to Wave32 translation. | no number given; never measured |
| `agent-a704bdecd4014b3f3` | `PIECES_EXTRA_STAGE` classifies the stage in the first extra slot of a graphics description as mesh and logs its packet. | diagnostic only, makes no pipeline, never run on a card (in findings) |
| `agent-a85b44ff044603df0` | Timing run tagging each command with where its bound buffers lie, plus notes on why the card is busy at low power and a room for windows in PC memory: `VICTORY_CMD_PLACEMENT`, `VICTORY_WINDOWS_ROOM`, `VICTORY_CARD_WINDOWS_MB`. | diagnostic only, no frame effect; `WINDOWS_ROOM` never run (in findings) |
| `agent-a85d25535a8a4b439` | `VICTORY_LIST_SUMMARY`: per-list facts worked out at close and used by refresh, copy spans and stale pass; also `VICTORY_WINDOWS_ROOM`. | LIST_SUMMARY -0.60 ms (lsum60) and -0.70 ms (lsum60b) median, p90 +0.10 and +0.60, on in launchers; WINDOWS_ROOM not run (in findings) |
| `agent-a8b60d86db692e9e0` | Merged the Kemerd fork: pixel pieces, D3D12 runtime by folder version, upload room, FSR 3 frame generation, preload, audio DSP, `VICTORY_HOME`, MFG Unlocker, `VICTORY_HEAP_VIEW`, `VICTORY_OWNERLESS_VIEWS`. | a merge of fork work, not a frame test; MFG Unlocker download not tested here (RTX 50 only); no ms number |
| `agent-a8f8bca267594e5a4` | Diagnostics for why an indirect draw does not match its pipeline and why the rectangle geometry stage was refused; no switch. | diagnostic only, no frame effect |
| `agent-a91f281dc703e450f` | One round of group barriers for a first-lane read's two exchanges in wave64 programs run as two host waves: `VICTORY_FIRSTLANE_FUSE`. | not measured |
| `agent-a9a86823488488ae3` | `VICTORY_REMAP_LAND_LATER` keeps texel read-backs while a mapping changes; `VICTORY_MAP_SAME` skips identical remaps. | not run in the game; not the cause of the missing ferns (ex1) (in findings) |
| `agent-aa555eb25c453eeb9` | Ported Kemerd commits: preload, placed-view fixes, `VICTORY_OWNERLESS_VIEWS`, `VICTORY_THREAD_TICKET`, array texture LOD; carries the `WINDOWS_ROOM` doc. | never measured here; ports of fork commits (preload, views) are superseded by branch a8b60 |
| `agent-aa643a24fdc87d845` | Frame generation: `VICTORY_DLSS_MODE` `ultra` and `ultraperformance` named alike in both parsers; says why the NGX `FRAME_GEN` path never turns on. | naming fix only, no frame effect; both parsers now accept either (in findings) |
| `agent-ab25605d1c435d447` | Open runs of guarded blocks with one VirtualProtect: `VICTORY_OPEN_RUNS`. | -0.4 ms, noisy (d2-d8) (in findings) |
| `agent-ab52f7a79172c951a` | Test devices made on the high-performance adapter, not the first DXGI lists. | test fix only, no frame effect |
| `agent-ab805e801530e07a3` | `VICTORY_SWEEP_SLOT_SHOWN=1`: the sweep drops dynamic descriptor slots that still show textures. | never run; read from the code only |
| `agent-abd436798d62c7252` | Wave64 to Wave32: lowers a 1024-thread LDS allocation compaction pass per host wave (first-lane `ds_add_rtn` reservation); no switch. | not measured; compiled, not run in the game |
| `agent-ac17bc77986ba1adf` | Settles wait for landings without the submission lock, plus lock hold times in the stats: `VICTORY_SETTLE_UNLOCKED`. | noise: off 52.3 / 51.5 ms median, on 51.9 / 51.1 (lock1); stays off (in findings) |
| `agent-ae32ba11c9b4dc904` | `VICTORY_FRAME_GEN_UI` scales the interface plane to the back buffer on the card and tags it. | fg2 run: planes' size warning gone, 2.00 shown per rendered; no frame time given (in findings) |
| `agent-aeb57715a5a2d8231` | Loader patches `VICTORY_GI_RES_SHIFT` and `VICTORY_GI_PATH=probes` for the GI target size. | never measured; the smaller-GI result is listed as no gain in tried.md (in tried.md) |
| `prompts-world` | `VICTORY_MOUSE=1` shows RMB, LMB and MOUSE caps for LT, RT and the right stick in the prompts. | prompt text only, no frame effect; in-world badges still Xbox glyphs (in findings) |
| `store-marks` | Programs mark the 64 KiB pieces they store to so the compares read only those: `VICTORY_STORE_MARKS`, `VICTORY_STORE_MARKS_USE`, `VICTORY_STORE_MARKS_CHECK`. | -0.57 ms mean, p95 -2.5 (sm1), but the check found about 100 changed pieces a frame with no mark (sm3), so the gain is partly false; not to be turned on (in tried.md) |
| `w60-flk` | `VICTORY_WIDE_KERNELS_OUT` leaves the twenty wave-wide programs out, a bisect switch for the 30/11 flicker. | not measured |
| `w60-guards` | A per-frame line counting what write tracking by protection costs (faults, protection calls, lock and claim waits). | diagnostic only, no frame effect |
| `w60-int` | `TELL_FIRST` tells the title before the lists' landing work; `PACE` holds the send thread's Present one period apart. | PACE p95 +0.16 +-0.33, TELL_FIRST p95 -0.68 +-0.33 (flk3): nothing to keep (in findings) |
| `w60-pace` | Hold the send thread's Present so calls are one sustained period apart: `VICTORY_PACE`. | p95 +0.16 +-0.33 (flk3), nothing to keep (in findings) |
| `w60-relay` | `VICTORY_TELL_FIRST` tells the title before the lists' own landing work. | p95 -0.68 +-0.33 ms in flk3: nothing to keep yet (in findings) |
| `w61-early` | `VICTORY_EARLY_SIGNAL=3` and `4` bound the line by landings. | not proven: 3 and 1 real vanishings in 25 s, level 4 costs p50 13 ms (in findings) |
| `w61-marks` | `MARKS=2` notes landings that kept the title's newer dwords (`LAND_NEWER`) as not the copy's own. | 8 vanishings in 180 s (flq2, flq3), `MARKS=1` 5 in 90 s: not a fix (in findings) |
| `wf_21b62547-052-1` | Card steps' reads and writes of a level as one gather dispatch per buffer: `VICTORY_CARD_GATHER`, `VICTORY_CARD_GATHER_MIN`. | 0.00 ms, p90 +0.70, off (in findings) |
| `wf_21b62547-052-2` | `VICTORY_CARD_MERGE` page counters only, then reverted: the card merge dispatch was never written. | never implemented |
| `wf_2a807df6-41c-4` | Loader hooks: `VICTORY_DUMP_TUNABLES`, `VICTORY_CASCADES_MAX`, `VICTORY_TUNABLES`, `VICTORY_GI_RES_SHIFT`, `VICTORY_GI_PATH`. | `CASCADES_MAX=2` -0.04 ms, no effect on draws (lod1, in findings); the rest never measured |
| `wf_436aed53-580-4` | `CLEAN_FAST` tells spans known to copy nothing from the copy's last answer under one look at the journal. | -0.72 ms p50, p95 -1.63 and -2.70 in two in-run A/Bs; submit -0.5 to -0.6, still off (in findings) |
| `wf_436aed53-580-5` | A thread waiting for a block's claim parks on the claim's word instead of yielding: `VICTORY_CLAIM_PARK`. | -0.2 ms, CPU -4 ms, off (in findings) |
| `wf_436aed53-580-6` | Software prefetch in the landing merge, dropped. | no gain: 25.3 ms with no hint, 28.5 with 8 lines, 36.8 with the whole page (offline loop) (in findings) |
| `wf_7116a40e-349-2` | Snapshot of uncommitted work: `REFRESH_HOT_FIRST`, `REFRESH_BIG_FIRST`, `SWEEP_SLOT_SHOWN`, `VICTORY_MOUSE` key caps, `OPEN_RUNS`. | not measured in game |
| `wf_7116a40e-349-3` | Launcher comment that the 7 ms of the builder's memory switches is not isolated; branch also carries `REFRESH_HOT_FIRST`, `SWEEP_SLOT_SHOWN`, `CARD_ROOM_FOR_TARGETS_MB`, `MOUSE` notes. | not measured; `HOT_FIRST` and `SWEEP_SLOT_SHOWN` never run in the game (in findings) |
| `wf_7116a40e-349-5` | Make textures in sparse pool blocks again in fuller ones, let the sweep drop slot-shown copies, start big refresh spans first: `VICTORY_POOL_RELOCATE`, `VICTORY_SWEEP_SLOT_SHOWN`, `VICTORY_REFRESH_HOT_FIRST`, `VICTORY_REFRESH_BIG_FIRST`, `VICTORY_OPEN_RUNS`, `VICTORY_MOUSE`. | not run in the game; `POOL_RELOCATE` and `REFRESH_HOT_FIRST` never measured (in findings) |
| `wf_7116a40e-349-6` | `VICTORY_RECT_GS_WRITTEN` reads only the components the vertex shader writes; carries the REFRESH_HOT_FIRST and `VICTORY_SWEEP_SLOT_SHOWN` notes. | not run in the game |
| `wf_7b70691f-5a7-1` | `VICTORY_MAP_SAME` skips page maps that show the same slice already. | not run in the game; main has a later version of it (in findings) |
| `wf_7b70691f-5a7-2` | Pipelines: `RECT_GS_WRITTEN` input layout guards, `COMPUTE_WAIT_MS` budget, `LIBRARY_STORE_LATER` and `LIBRARY_SAVE_S`, `PIPELINE_WAIT_*` (ideas from a fork). | not measured; `RECT_GS_WRITTEN` and `LIBRARY_STORE_LATER` are on by default in main |
| `wf_7b70691f-5a7-3` | Heap drop forgets its run in memory::HEAPS, and a null CBV description clears the slot record (ideas from another fork); worktree base carried `VICTORY_DESCRIPTOR_FAST`, `VICTORY_SWEEP_SLOT_SHOWN`. | not measured |
| `wf_7b70691f-5a7-4` | gfx10 decoder fix: operandless VOP1 take no literal, VOP3 v_cmpx writes EXEC. | not measured |
| `wf_97024549-18a-1` | `VICTORY_BUS_CENSUS=1` counts the bytes named to the card each frame, by the heap they sit in. | diagnostic only, no frame effect |
| `wf_a3c4aa78-f7d-1` | `MEMORY_EMPTY_WHY=1` reports what the pages shaders find empty are (99% refused as not committed). | diagnostic only, not run on a card, no frame effect (in findings) |
| `wf_a3c4aa78-f7d-2` | Count the title's view records past the capped host view heap: `VICTORY_VIEW_CENSUS`. | diagnostic only, no frame effect |
| `wf_a3c4aa78-f7d-3` | `VICTORY_PIPELINE_PIECES` and `_ONLY`: counters of pipelines made from pieces, logs device method 0x1b8 arguments. | diagnostic only, no frame effect |
| `wf_a3c4aa78-f7d-4` | `VICTORY_RECHECK_WATCH`: textures picked by index ask the write watch instead of a fingerprint, with a rate line. | not measured |
| `wf_a3c4aa78-f7d-5` | `UPLOAD_POOL=1` keeps list upload buffers in size classes and reuses them (111,000 MakeResident in 4.5 min). | waits for mapped memory 9.7 to 1.0 s, p50 30.3 to 29.8 ms (pool2); on by default in main (in findings) |
| `wf_a3c4aa78-f7d-6` | Reflections stand-in takes the depth of the rays' image size for a miss variant: `VICTORY_AMBIENT_MISS_IMAGE_DEPTH`. | not measured |
| `wf_a3c4aa78-f7d-7` | `VICTORY_SHADER_FAIL_CONTEXT` logs the stage, roots and instructions around a failing offset. | diagnostic only, no frame effect |
| `wf_a3f3ef57-16c-1` | `VICTORY_INDIRECT_MERGE_CARRY`: joins draws that differ in root constants into one ExecuteIndirect run. | not run in the game; on the micro-benchmark a loss under about 16 records, so not a win until an A/B says so |
| `wf_a3f3ef57-16c-2` | `HOT_ON_CARD` gives windows of title memory the card room by what shaders read, not first-come. | not measured; stays off in main (in findings) |
| `wf_a3f3ef57-16c-3` | Wave64 programs in two host waves leave out meetings before LDS accesses that order nothing: `VICTORY_WAVE_BARRIER_CUT`. | not measured |
| `wf_a3f3ef57-16c-4` | `VICTORY_ASK_UNION` asks a submission's write-watch ranges in one pass over their union. | p50 -0.06 +-0.08 ms, p95 +0.71 +-0.67 (rel-union1): not enabled (in findings) |
| `wf_b37c2cb3-f01-1` | `VICTORY_DESCRIPTOR_FAST`: fewer COM calls for descriptors (batched CopyDescriptors, bitmask allocator). | flat (in tried.md) |
| `wf_b37c2cb3-f01-2` | `MAPPED_CACHE=1` keeps the readable title pages across submissions (idea from a fork); `SOFT_VIEWS`. | not run in the game, never measured (in findings) |
| `wf_b37c2cb3-f01-3` | Leave out root argument and vertex/index buffer calls that set what the host list already has: `VICTORY_ROOT_DEDUPE`. | not measured |
| `wf_c35710ff-8fa-1` | `VICTORY_AMBIENT_RT` floors the estimate under the title's light with RT on; `VICTORY_GI_PROBE` diagnostics. | not run in the game |
| `wf_c35710ff-8fa-2` | `VICTORY_AMBIENT_V2=1`: a brighter ambient stand-in with closed-form bounces and a floor. | not run in the game |
| `wf_c35710ff-8fa-3` | `BVH_REFIT_EVERY=<n>` leaves in-place bottom-level refits out on the frames between (needs `RT_NATIVE`). | not run in the game; would save at most ~0.4 ms |
| `wf_e53a9c13-a65-1` | Run the title's compute queues on a real compute host queue with cross-queue fences: `VICTORY_ASYNC_COMPUTE`. | +0.6 ms (+0.71, p90 +2.3 in nk9), off (in findings) |
| `wf_e53a9c13-a65-2` | `VICTORY_PREP_WORKERS` and `VICTORY_PREP_MODEL`: prepare submission groups beside each other (step 0, tickets); the dispatcher is not written. | nothing measured; dispatcher never written (in findings) |
| `wf_e53a9c13-a65-4` | `VICTORY_SHADER_HOT`: fused first-lane exchange, exchange slots in turn, handle hoisting, barrier-free LDS clears. | group barriers 5,361 to 3,414 by count; card ms not measured (in findings) |
| `wt-int` | The restructure branch: `STORE_MARKS` (programs mark the pieces they write), `SHADER_UNIFORM_CB` (constant buffer twins of table buffer views), `STORE_MARKS_CHECK`, meter split. | `STORE_MARKS` -0.57 mean, p95 -2.5 (sm1) but ~100 unmarked changed pieces a frame (sm3), partly false; `SHADER_UNIFORM_CB` 1: card 19.52 vs 19.50, 2: 20.77, none (in findings) |
| `wt-marks` | Repair of store marks: a draw counts as marked only if every view it stores through is found, shared pieces and other queues compared whole: `VICTORY_STORE_MARKS`, `VICTORY_STORE_MARKS_CHECK`. | no run result in the dossier; `STORE_MARKS_USE` in-run was flat, card +0.11 (rs12020041-mk); not to be turned on (in findings) |
| `wt-nulls` | `VICTORY_NULL_*` switches in the A/B leave out one kind of card command (copies, clears, barriers, DLSS, present copy) and `VICTORY_BURN_ECL` burns extra submissions. | diagnostic only, no frame effect |
| `wt-uni` | `VICTORY_SHADER_UNIFORM_CB`: scalar loads of a table buffer read a constant buffer view twin. | `=1` 19.52 / p95 26.4 against 19.50 / 25.5 off, `=2` p95 30.4: no gain (rsc-u0c, in tried.md) |
