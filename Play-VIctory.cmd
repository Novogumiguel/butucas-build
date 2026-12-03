@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "diag="
if /i "%~1"=="diag" set "diag=1"
if not "%~1"=="" if /i not "%~1"=="pareto-residency" if not defined diag (
  echo Usage: Play-VIctory.cmd [pareto-residency^|diag] 1>&2
  echo   diag: the diagnostics build, its log in %%VICTORY_DATA_DIR%%\last-diag.log 1>&2
  exit /b 2
)
rem local.cmd (not in Git): this PC's own paths, for example: if not defined VICTORY_GAME_DIR set "VICTORY_GAME_DIR=D:\somewhere"
if exist "%~dp0local.cmd" call "%~dp0local.cmd"
if not defined VICTORY_GAME_DIR set "VICTORY_GAME_DIR=%~dp0game"
set "game_exe=%VICTORY_GAME_DIR%\game_scarlett_master.exe"
if not exist "%game_exe%" set "game_exe=%VICTORY_GAME_DIR%\gta6.exe"
if not exist "%game_exe%" (
  echo Set VICTORY_GAME_DIR ^(local.cmd^) to the folder of your own legally obtained copy, with the title's executable. 1>&2
  exit /b 2
)
set "runner=%~dp0victory-3d-rtx-pareto-residency.exe"
if not exist "%runner%" set "runner=%~dp0target\release\victory.exe"
if defined diag set "runner=%~dp0target\diag\victory.exe"
rem VICTORY_RUNNER: an exe of its own (capture.sh runs the copy it made when the run was asked for).
if defined VICTORY_RUNNER set "runner=%VICTORY_RUNNER%"
if not exist "%runner%" (
  echo No %runner%. Build it: cargo build --release --locked -p victory 1>&2
  echo   or, for diag: cargo build --locked --profile diag -p victory --features diagnostics 1>&2
  exit /b 2
)
rem VICTORY_TUDO=1: the set that is compiled and not run yet, on together (scripts\tudo.cmd; Play-VIctory-tudo.cmd sets it).
if "%VICTORY_TUDO%"=="1" call "%~dp0scripts\tudo.cmd"
rem The console the title sees: series-s (what is measured) or series-x. Launcher.cmd sets this and the rest of a player's choices.
if not defined VICTORY_CONSOLE set "VICTORY_CONSOLE=series-s"
rem The frame rate: letters half seen through in the top right corner (2), the box in the left one (1) or nothing (0).
if not defined VICTORY_FPS_LINE set "VICTORY_FPS_LINE=2"
rem A full screen window gets a swap chain of the screen's size: the system shows our buffers as they are (independent flip)
if not defined VICTORY_SCREEN_SWAP set "VICTORY_SCREEN_SWAP=1"
if not defined VICTORY_AMBIENT_AIR set "VICTORY_AMBIENT_AIR=1.5"
if not defined VICTORY_CACHE_DIR set "VICTORY_CACHE_DIR=D:\VIctory-data\cache-pareto"
if not defined VICTORY_DATA_DIR set "VICTORY_DATA_DIR=D:\VIctory-data\data"
rem Without the title folder the world never loads: every read of a compressed texture fails, and the title's own watchdog ends the run.
set "title_dir=%VICTORY_TITLE_DIR%"
if not defined title_dir set "title_dir=%VICTORY_DATA_DIR%\title"
if not exist "%title_dir%\bcpack-tables.bin" (
  echo No title folder at "%title_dir%": see "Playing" in README.md. 1>&2
  exit /b 2
)
if not defined VICTORY_TEXTURE_NO_WAIT set "VICTORY_TEXTURE_NO_WAIT=1"
if not defined VICTORY_RELAY set "VICTORY_RELAY=2"
if not defined VICTORY_WIDE_BACK set "VICTORY_WIDE_BACK=1"
if not defined VICTORY_CARD_REHASH_RUNS set "VICTORY_CARD_REHASH_RUNS=1"
if not defined VICTORY_JOIN_COPIES set "VICTORY_JOIN_COPIES=1"
if not defined VICTORY_INDIRECT_WINDOW set "VICTORY_INDIRECT_WINDOW=1"
if not defined VICTORY_RELAY_COPY set "VICTORY_RELAY_COPY=1"
if not defined VICTORY_CARD_STEPS set "VICTORY_CARD_STEPS=2"
if not defined VICTORY_INDIRECT_BATCH set "VICTORY_INDIRECT_BATCH=2"
if not defined VICTORY_MAP_THREADS set "VICTORY_MAP_THREADS=1"
if not defined VICTORY_CARD_AWAKE set "VICTORY_CARD_AWAKE=1"
if not defined VICTORY_SHOW_AFTER set "VICTORY_SHOW_AFTER=1"
rem The cuts of 29/11 (docs/findings.md "FPS at dusk, 29/11"), each with its run.
rem no keep-awake dispatches on the card while it works (-2.5, -2.8, -1.8 ms p50 in three dusk runs: s10, cw0, cw1).
if not defined VICTORY_AWAKE_REST set "VICTORY_AWAKE_REST=1"
rem A declared write covers the 64 KiB pieces the compares ever saw change (-0.6, -0.7 ms: cbvab1, p0ab3); COMPARE_HOT keeps that history.
if not defined VICTORY_COMPARE_HOT set "VICTORY_COMPARE_HOT=1"
if not defined VICTORY_DECLARE_LEARNED set "VICTORY_DECLARE_LEARNED=1"
rem the steps' fills go to the card as one table and a dispatch (-0.28 ms, p90 -0.7: gp1).
if not defined VICTORY_FILL_BATCH set "VICTORY_FILL_BATCH=1"
if not defined VICTORY_BAR_POOL set "VICTORY_BAR_POOL=1"
rem Blocks of 8 MiB for the pools of windows and copies, not 64: holes 1,583 to 1,042-1,173 MB, commit -0.4 GB, card -0.3 GB, no freeze (mb0 against mbk8, 2/12).
if not defined VICTORY_BAR_BLOCK_MB set "VICTORY_BAR_BLOCK_MB=8"
if not defined VICTORY_COPY_BLOCK_MB set "VICTORY_COPY_BLOCK_MB=8"
rem a waterfall loop proven once stays proven in a program's other forms (decal pass 148 -> 40 group barriers).
if not defined VICTORY_WATERFALL_FORMS set "VICTORY_WATERFALL_FORMS=1"
rem the send thread records our own lists (-1.2 ms p50, -4.0 ms of the submitting thread: m4).
if not defined VICTORY_RECORD_BEHIND set "VICTORY_RECORD_BEHIND=1"
rem and the list that sends changed bytes to the card (-1.1 ms p50 with the one before: m4).
if not defined VICTORY_SENDS_BEHIND set "VICTORY_SENDS_BEHIND=1"
if not defined VICTORY_CARD_BEHIND set "VICTORY_CARD_BEHIND=1"
if not defined VICTORY_SECTION_MB set "VICTORY_SECTION_MB=16"
rem list threads: what a list holds is looked up once (-12 to -21 ms of their CPU a frame, -1.0 to -1.5 ms p50: s2, v1).
if not defined VICTORY_LIST_HOLDS set "VICTORY_LIST_HOLDS=1"
rem a table entry is read once (-8 ms of CPU a frame, -0.9 ms p50: v1).
if not defined VICTORY_TABLE_ENTRY_ONCE set "VICTORY_TABLE_ENTRY_ONCE=1"
rem a table named before is not named again (-7 ms of CPU a frame, -0.6 ms p50: v1).
if not defined VICTORY_TABLE_NAMED set "VICTORY_TABLE_NAMED=1"
rem views that are ready are not asked again (-4 ms of CPU a frame).
if not defined VICTORY_READY_VIEWS set "VICTORY_READY_VIEWS=1"
rem small gains of CPU, on because they are gains: m2, m3, m4.
if not defined VICTORY_SRV_FAST set "VICTORY_SRV_FAST=1"
if not defined VICTORY_CBV_FAST set "VICTORY_CBV_FAST=1"
if not defined VICTORY_SUBMIT_SCRATCH set "VICTORY_SUBMIT_SCRATCH=1"
if not defined VICTORY_EXACT_SWEEP_RARE set "VICTORY_EXACT_SWEEP_RARE=1"
if not defined VICTORY_WIDE_WAKE_SLEEPERS set "VICTORY_WIDE_WAKE_SLEEPERS=1"
rem threads remember the window that answered an ask (-0.6 ms p50, -3.0 ms of the list threads: a2).
if not defined VICTORY_BUFFER_COPY_FAST set "VICTORY_BUFFER_COPY_FAST=1"
rem window asks look with the lock shared first (-1.1 ms of the list threads: a2).
if not defined VICTORY_LOOSE_READ_FIRST set "VICTORY_LOOSE_READ_FIRST=1"
rem tables read by many threads are locked a shard each (-2.0 ms of CPU a frame: a2).
if not defined VICTORY_LOCK_SHARDS set "VICTORY_LOCK_SHARDS=1"
rem protection calls joined over runs of blocks, clean refreshes remembered (-0.14 and -0.11 ms p50 over six runs, d2-d8).
if not defined VICTORY_OPEN_RUNS set "VICTORY_OPEN_RUNS=1"
if not defined VICTORY_REFRESH_MEMO set "VICTORY_REFRESH_MEMO=1"
rem the submitting thread: fronts joined flat (-0.59 ms of it), the under-flight compare spread (-0.59), the cheap clean test (-0.52): a3, a4.
if not defined VICTORY_JOIN_FLAT set "VICTORY_JOIN_FLAT=1"
if not defined VICTORY_UNDER_SPREAD set "VICTORY_UNDER_SPREAD=1"
if not defined VICTORY_CLEAN_FAST set "VICTORY_CLEAN_FAST=1"
rem retired in batches, copies claimed without a park (-7 and -4 ms of CPU a frame, -0.5 and -0.9 ms p50: a4, a5).
if not defined VICTORY_RETIRE_BATCH set "VICTORY_RETIRE_BATCH=1"
if not defined VICTORY_CLAIM_PARK set "VICTORY_CLAIM_PARK=1"
rem smaller gains of the same runs, on because they are gains.
if not defined VICTORY_STALE_FROM_SPANS set "VICTORY_STALE_FROM_SPANS=1"
if not defined VICTORY_STEPS_SPLIT_REFRESH set "VICTORY_STEPS_SPLIT_REFRESH=1"
if not defined VICTORY_CARD_WORK_SIDE set "VICTORY_CARD_WORK_SIDE=1"
if not defined VICTORY_REMAP_LAND_LATER set "VICTORY_REMAP_LAND_LATER=1"
if not defined VICTORY_ASK_STANDS_FIRST set "VICTORY_ASK_STANDS_FIRST=1"
if not defined VICTORY_TARGET_NO_MAPPING set "VICTORY_TARGET_NO_MAPPING=1"
rem mesh pipelines given as pieces are made from the book's own containers (11,700 were refused).
if not defined VICTORY_PIECES_MESH set "VICTORY_PIECES_MESH=1"
rem windows and scratch in the card's memory over the bus: 3.1 GB less of the PC's memory and no paging (b1, b2).
if not defined VICTORY_SCRATCH_BAR_MB set "VICTORY_SCRATCH_BAR_MB=1024"
rem The stand-in for the traced bounce light at 1.5 of its estimate: at 0.8 the sunset cell's walls, bunk and posters stayed
rem near black against the console's picture; at 1.5 they show (amb-a15 against lt-play, same scene, same 33 ms p50).
if not defined VICTORY_AMBIENT set "VICTORY_AMBIENT=1.5"
rem Pipelines left out (pipeline/make.rs leave_out; F1 menu): without VICTORY_LEAVE_OUT the list is the title's facts' leave_out (a decal heap's defrag and a heat haze pass).
rem Ray tracing off by default: the title's own builder and traversal (docs/fork-ray-tracing.md) make the stand-in light above step
rem aside, and the cell came out dark with it (runs air15, fg1: dark; kemset-dlss, nowait-fg with the builder off: lit, 38.6 ms p50,
rem 49.9 ms p99 with frame generation). VICTORY_BVH_BUILDER=1 turns it on.
if not defined VICTORY_BVH_BUILDER set "VICTORY_BVH_BUILDER=0"
rem The builder's memory switches only with the builder: with it off they cost the frame 7 ms (bis-bvhoff 40.0 ms against 47.0, RT off).
if "%VICTORY_BVH_BUILDER%"=="1" if not defined VICTORY_BVH_ONE_ARENA set "VICTORY_BVH_ONE_ARENA=1"
if "%VICTORY_BVH_BUILDER%"=="1" if not defined VICTORY_BVH_FAST_MEM set "VICTORY_BVH_FAST_MEM=1"
if "%VICTORY_BVH_BUILDER%"=="1" if not defined VICTORY_BVH_SIZES_SYNC set "VICTORY_BVH_SIZES_SYNC=1"
if "%VICTORY_BVH_BUILDER%"=="1" if not defined VICTORY_BVH_FAULTS_ALL set "VICTORY_BVH_FAULTS_ALL=16384"
if not defined VICTORY_THIN set "VICTORY_THIN=1"
rem VICTORY_FOUND_KEEP: the threads keep what they found of the buffer map when a buffer is made or a copy comes (ported from VIctory-Fast; in-run A/B -0.55 ms).
if not defined VICTORY_FOUND_KEEP set "VICTORY_FOUND_KEEP=1"
rem Controls: a choice the player made (launcher Controles tab or F1 menu, in %LOCALAPPDATA%\victory\controls.txt) wins over the next four defaults and VICTORY_KEY_<CONTROL>.
rem VICTORY_PROMPTS: the button prompts follow the device last used (auto), or are fixed: xbox, ps, keys.
if not defined VICTORY_PROMPTS set "VICTORY_PROMPTS=auto"
rem VICTORY_MOUSE: the mouse looks (right stick), left/right/middle = RT/LT/R3, wheel = d-pad up/down, and the window holds the cursor
rem (Alt, Alt+Tab, another window in front or the F1 menu let it go). =0 leaves the mouse free. Tuning (read in gameinput/mouse.rs):
rem VICTORY_MOUSE_SENS (default 1), VICTORY_MOUSE_INVERT_Y=1, VICTORY_MOUSE_DEADZONE (default 0.2), VICTORY_MOUSE_WHEEL=bumpers (LB/RB).
if not defined VICTORY_MOUSE set "VICTORY_MOUSE=1"
rem Mouse sensitivity: raise it for a faster camera (1 was too slow in play).
if not defined VICTORY_MOUSE_SENS set "VICTORY_MOUSE_SENS=3"
if not defined VICTORY_JOIN_PARTS set "VICTORY_JOIN_PARTS=16"
if not defined VICTORY_UPLOAD_AHEAD set "VICTORY_UPLOAD_AHEAD=1"
rem The title's fence wait sleeps on the fence's value instead of spinning on Sleep(0): 0.22 CPU less, frame
rem the same, picture untouched (fcpark3, claude/free-cores). Needs fence_park in the title folder's facts.
if not defined VICTORY_FENCE_PARK set "VICTORY_FENCE_PARK=1"
rem Our present is held to the tick (high-resolution timer at time-critical priority plus a short spin) and for the
rem card's end of the frame: presents p95 17.13 -> 16.79, p99 18.81 -> 17.31 at the floor (pdl-1203-0058).
if not defined VICTORY_PRESENT_DEADLINE set "VICTORY_PRESENT_DEADLINE=1"
if not defined VICTORY_PRESENT_LEAD_US set "VICTORY_PRESENT_LEAD_US=4000"
rem Store marks: programs say which pieces of a copy they wrote, and the compare leaves out the others. Live with the check on
rem the whole run: 0.00 pieces changed with no mark (stack4, stack5). Both change the translations (cache key): the first run
rem after a build with them is cold until `victory preload` has run.
if not defined VICTORY_STORE_MARKS set "VICTORY_STORE_MARKS=1"
rem The loop guard's spin left in the translator: a compute wave with no live lane leaves at once (-0.46 ms in the replay, exact
rem by the translator's own test, docs/findings.md).
if not defined VICTORY_LOOP_LANE_EXIT set "VICTORY_LOOP_LANE_EXIT=1"
rem Typed stores and narrowed copies get their marks too, argument clamps go where the title barred the copy for
rem indirect reads, and the 1 s sweep runs beside the submit thread: card busy p50 18.82 -> 17.70, frames p95
rem 28.7 -> 24.7 on the street (fl3/fl5-1203, picture checked).
if not defined VICTORY_STORE_MARKS_TYPED set "VICTORY_STORE_MARKS_TYPED=1"
if not defined VICTORY_STORE_MARKS_NARROW set "VICTORY_STORE_MARKS_NARROW=1"
if not defined VICTORY_CLAMP_GONE set "VICTORY_CLAMP_GONE=1"
if not defined VICTORY_SWEEP_WORKER set "VICTORY_SWEEP_WORKER=1"
rem The title's naming of an argument copy holds for later lists too: 1706 of 3961 executions read straight, no hang
rem (fl7-1203); marks of computed-index views: whole compares 5134 -> 314 a frame, CHECK 0.00.
if not defined VICTORY_CLAMP_CARRY set "VICTORY_CLAMP_CARRY=1"
rem A record inside an address range the title barred for indirect reads is read where it lies: all 3946 executions
rem straight, card busy p50 17.07 -> 16.55 (pm1-1203, picture checked).
if not defined VICTORY_CLAMP_RANGE set "VICTORY_CLAMP_RANGE=1"
rem The present clears only the bars beside the picture; same picture (cl2-1203).
if not defined VICTORY_PRESENT_LEAN set "VICTORY_PRESENT_LEAN=1"
rem R2's chunk area in CPU-visible card memory, the title's tables in a ring of PC memory in front of it, R3 and R4
rem on the watch path: screen p50 19.12 -> 17.94, p95 25.63 -> 24.82, submit chain -4 ms (nb0 against nn7, nn8-1203).
if not defined VICTORY_NATIVE_R2 set "VICTORY_NATIVE_R2=2"
rem The line looks again every 20 us for the first 1.5 ms of a wait nothing announces (a memory value the title's CPU
rem writes): screen p50 17.94 -> 17.52, p95 24.82 -> 23.89 (nn8 against ls1-1203).
if not defined VICTORY_LINE_SPIN set "VICTORY_LINE_SPIN=1"
rem One copy per list for repeated asks of the same card bytes (cl3-1203: p50 -0.27, p95 -0.26 ms, list CPU -2.5 ms a frame, 73 pairs; picture cfo1-1203-1345: 0 pops in either arm, ferns absent 0).
if not defined VICTORY_CARD_FILL_ONCE set "VICTORY_CARD_FILL_ONCE=1"
rem Two card arenas over R2 and R3/R4 but the pools and blocks the title's CPU reads: asked bytes -70%, submit chain
rem -1 ms, screen p50/p95 -0.5/-0.8 in two pairs (wd2/bw0, wd3/bw1-1203); no hitch after the load fix (wd4).
if not defined VICTORY_NATIVE_R2_LAYOUT set "VICTORY_NATIVE_R2_LAYOUT=wide"
rem Levels on demand stays off: with it on the cell interior lit only by bounce light came out a silhouette, with it off
rem walls, bed and posters were lit at the same frame time (runs 1128-0220 and 1128-0237, p50 31.0 and 30.1 ms,
rem 60 fps, no frame generation). play.rs and play-foxhound.ps1 already had 0.
if not defined VICTORY_LEVELS_ON_DEMAND set "VICTORY_LEVELS_ON_DEMAND=0"
if not defined VICTORY_LEVELS_MIN_KB set "VICTORY_LEVELS_MIN_KB=256"
if not defined VICTORY_WINDOW_KB set "VICTORY_WINDOW_KB=256"
if not defined VICTORY_WINDOW_TAILS set "VICTORY_WINDOW_TAILS=1"
rem windows of private title memory in the card's memory over the bus, not read in place over it each time (PCIe rx 7.0 -> 5.6 GB/s, 29.8 -> 28.1 ms p50: c1, c2).
if not defined VICTORY_INPLACE set "VICTORY_INPLACE=0"
if not defined VICTORY_WINDOWS_BAR_MB set "VICTORY_WINDOWS_BAR_MB=4096"
if not defined VICTORY_CARD_BUFFERS_MIN_KB set "VICTORY_CARD_BUFFERS_MIN_KB=64"
if not defined VICTORY_CARD_BUFFERS_MB set "VICTORY_CARD_BUFFERS_MB=1024"
rem VICTORY_CARD_BUDGET_MB is not set here. Held to 6800 MB (d68a2bd) the card still had 9.1 GB in use, so every copy of a title buffer
rem was refused a place on the card (shadow::card_room_for: 704 turned down, 200 MB) and the passes that read them went over the bus:
rem the card's frame 28.4 ms (rt-p4, budget 10931) to 71.7 ms (out-base), one dispatch 0.16 to 22-39 ms. docs/findings.md has the runs.
rem The texture queue leaves the ray-tracing arena's room free instead (memory::arena_room_kept): the limit follows the system's budget.
if not defined VICTORY_CARD_ROOM_FOR_ARENA set "VICTORY_CARD_ROOM_FOR_ARENA=1"
rem The room kept for render targets stays at its 3,072 MB although they hold 1.05 GB here: given up (VICTORY_CARD_ROOM_FOR_TARGETS_MB=1400
rem with a 20 s settle, vram2-1127-1851) the textures took 1 GB more and the card stood at 10.8 GB of 11.08, the card's frame 22 -> 55 ms.
rem The queue's rule counts the free ranges in its blocks as room, and they are memory in use: the targets' reserve was hiding that.
rem Samplers in a table, so pipelines with them are kept in the library and not made again every run
rem (st2-load: 2263 loaded, 246 made, against 1,000-1,600 made; no draw refused).
if not defined VICTORY_PIPELINE_SAMPLER_TABLE set "VICTORY_PIPELINE_SAMPLER_TABLE=1"
rem A table tail of 1024 samplers, and a stage whose samplers are a run inside a block made already shares it: fg2-1127-1710 used 644
rem slots, left no stage static and made no pipeline outside the library (tail 256, auto1: 338 static, 325 made; 512, fg1: 91 and 90);
rem no draw dropped for want of room.
if not defined VICTORY_SAMPLER_TAIL set "VICTORY_SAMPLER_TAIL=1024"
if not defined VICTORY_SAMPLER_SUBRUN set "VICTORY_SAMPLER_SUBRUN=1"
rem The console's address modes 7 and 8 (mirror once with a border) as MIRROR_ONCE, as the console numbers them and the shader
rem decoder already does, in place of CLAMP (sampler.rs). Not yet seen in a run.
if not defined VICTORY_SAMPLER_MODES_FULL set "VICTORY_SAMPLER_MODES_FULL=1"
rem 512 idle host lists and not 128 on a PC with 32 GB (list.rs): lists given back past 128 were made again with their
rem budget and batch buffers, each waited for until resident and mapped. wide1b-1128-0522 against upbase-1128-0432: lists
rem let go 43,405 to 78, waits for mapped memory 27.1 to 9.4 s, p50 31.4 to 30.3 ms, p99 51.2 to 49.1; idlewide-1128-0500
rem (134 pairs) median -0.30 ms, p90 -0.05.
if not defined VICTORY_IDLE_LISTS_WIDE set "VICTORY_IDLE_LISTS_WIDE=1"
if not defined VICTORY_WAIT_RESIDENT set "VICTORY_WAIT_RESIDENT=0"
rem 512 MB of spare 4 MiB scratch chunks and not 128 on a PC with 32 GB (host.rs SPARE_WIDE): past 128 they were made again,
rem 88,500 in 7 minutes, each waited for until resident. abspare-1128-0545 (121 pairs): median -1.70 ms, p90 -4.30;
rem spare1-1128-0554 against wide1b-1128-0522: waits for new memory 135,000 (37.8 s) to 46,000 (15.3 s), max frame 77 to 64 ms.
if not defined VICTORY_SPARE_CHUNKS_WIDE set "VICTORY_SPARE_CHUNKS_WIDE=1"
rem List upload buffers kept in classes and used again (host.rs upload_pool), with the card steps let go first so they
rem come back: pool2-1128-0606 took 19,976 of 20,000 from the pool, waits for mapped memory 9.7 to 1.0 s, p50 30.3 to
rem 29.8 ms, p99 48.6 to 48.2 against spare1-1128-0554 (same AT; read at load).
if not defined VICTORY_UPLOAD_POOL set "VICTORY_UPLOAD_POOL=1"
rem Read-back buffers kept in classes and used again (host.rs read_back_kept) instead of one made per copy back
rem (about 65,000 a run): abrback-1128-0812 (129 pairs) median -0.10 ms, p90 -0.30; abuav-1128-0835 (131 pairs)
rem median -0.20, p90 -0.10, 80 better. Small, but the same sign in both runs; 4.2 to 4.9 a frame from the pool.
if not defined VICTORY_READBACK_POOL set "VICTORY_READBACK_POOL=1"
rem Small gains that kept their sign in two in-run A/Bs (abnight1-1128-0311, abfast-1128-0950): idle lists kept under
rem pressure (POOL_CRITICAL_KEEP, median -0.10 and -0.15 ms) and host reads waiting only for their own flights
rem (HOST_READ_WAIT, -0.10 and -0.10 ms), p90 not worse in either.
if not defined VICTORY_POOL_CRITICAL_KEEP set "VICTORY_POOL_CRITICAL_KEEP=1"
if not defined VICTORY_HOST_READ_WAIT set "VICTORY_HOST_READ_WAIT=1"
rem Six list threads, not eight: thin6-1128-0700 29.8/38.7 and allon-1128-0956 29.2/38.8 ms (p50/p95) against
rem thin8-1128-0644 30.5/39.4 and cs0-1128-0741 30.0/39.1 at the same AT (read at load, so separate runs).
if not defined VICTORY_THIN_THREADS set "VICTORY_THIN_THREADS=6"
rem descriptors a list was translated with are looked at again at its submission: meshes, hair and plants went missing for a frame (vf3-1201-1520).
if not defined VICTORY_THIN_VERIFY set "VICTORY_THIN_VERIFY=1"
rem What a list touches summed once at its close instead of walked again on the submitting thread (host/summary.rs):
rem lsum60-1128-1004 median -0.60 ms (35 of 45 pairs better), lsum60b-1128-1010 -0.70 ms (46 of 59), but p90 +0.10
rem and +0.60 ms. On because the owner asked for every consistent median gain; turn it off if p90 matters more.
if not defined VICTORY_LIST_SUMMARY set "VICTORY_LIST_SUMMARY=1"
rem A title store that faults on a guarded block is done through our own view and the thread goes on (titlewrite.rs):
rem abwideB-1128-1045 median -0.55 ms (41 of 68 pairs better, p90 -1.65), abwin-1128-1058 -0.70 ms (47 of 70, p90 -0.70).
if not defined VICTORY_STORE_BESIDE set "VICTORY_STORE_BESIDE=1"
rem Console-layout fixes and load and flicker fixes of 28/11, on together at the owner's request (allonb-1128-1201: p50 30.1, p95 42.7 ms, warm, no crash); not A/B-ed one by one.
if not defined VICTORY_RECT_GS_WRITTEN set "VICTORY_RECT_GS_WRITTEN=1"
if not defined VICTORY_DERIVED_PIPELINES set "VICTORY_DERIVED_PIPELINES=1"
if not defined VICTORY_LOG_ASYNC set "VICTORY_LOG_ASYNC=1"
if not defined VICTORY_RTV_STRIDE_112 set "VICTORY_RTV_STRIDE_112=1"
if not defined VICTORY_HEAP_PASS_WARM set "VICTORY_HEAP_PASS_WARM=1"
if not defined VICTORY_TEXTURE_FIRST_UPLOAD set "VICTORY_TEXTURE_FIRST_UPLOAD=1"
if not defined VICTORY_FLIP_REQUEUE set "VICTORY_FLIP_REQUEUE=1"
if not defined VICTORY_KEEP_SHOWN set "VICTORY_KEEP_SHOWN=3"
if not defined VICTORY_FLIP_CHANGED_REQUEUE set "VICTORY_FLIP_CHANGED_REQUEUE=1"
rem The ray-tracing resolve and ray activation run without the builder too (mirror showed the sky, checkerboarded); not run in the game yet.
if not defined VICTORY_REFLECT_FIX set "VICTORY_REFLECT_FIX=1"
rem Graphics pieces get the heap pointers compute pieces get (789 of 931 untranslated shaders in live-main had no heap base); not run in the game yet.
if not defined VICTORY_PIECES_GRAPHICS_FIX set "VICTORY_PIECES_GRAPHICS_FIX=1"
rem s_pack_*_b16 and the fixed-position pixel input translated (fix-pixel-xlate); not run in the game yet.
if not defined VICTORY_SHADER_PACK16 set "VICTORY_SHADER_PACK16=1"
rem an address of two computed terms translated (315 vertex shaders in base-a); not run in the game yet.
if not defined VICTORY_SHADER_ADDR2 set "VICTORY_SHADER_ADDR2=1"
rem translation gaps of the error ledger (vertex fetch formats, input read in two modes, select on a constant mask, raw graphics addresses, FP16 input with one half).
if not defined VICTORY_SHADER_RAW_GRAPHICS set "VICTORY_SHADER_RAW_GRAPHICS=1"
if not defined VICTORY_PIECES_HEAP_PAIR set "VICTORY_PIECES_HEAP_PAIR=1"
if not defined VICTORY_SHADER_BFM64 set "VICTORY_SHADER_BFM64=1"
if not defined VICTORY_SHADER_MASK_SELECT set "VICTORY_SHADER_MASK_SELECT=1"
if not defined VICTORY_SHADER_PS_MIXED_INTERP set "VICTORY_SHADER_PS_MIXED_INTERP=1"
if not defined VICTORY_SHADER_FETCH_FORMATS set "VICTORY_SHADER_FETCH_FORMATS=1"
if not defined VICTORY_PIECES_FP16_HALF set "VICTORY_PIECES_FP16_HALF=1"
rem the first send's memory made ahead (1 GiB) and its pages copied in pieces: the boot takes of 0.5 to 1.2 s; the dynamic descriptor ring bigger, waited for instead of a table not made.
if not defined VICTORY_FIRST_SEND_AHEAD set "VICTORY_FIRST_SEND_AHEAD=1"
if not defined VICTORY_FIRST_SEND_MB set "VICTORY_FIRST_SEND_MB=1024"
if not defined VICTORY_PRETAKE_PIECES set "VICTORY_PRETAKE_PIECES=1"
if not defined VICTORY_DYNAMIC_SLOTS set "VICTORY_DYNAMIC_SLOTS=524288"
if not defined VICTORY_DYNAMIC_WAIT set "VICTORY_DYNAMIC_WAIT=1"
rem full-screen rectangle passes get the screen budget and workers (cold-cache drops of has-host); not run in the game yet.
if not defined VICTORY_SCREEN_RECTS set "VICTORY_SCREEN_RECTS=1"
rem the in-scatter image is clamped before the raymarch reconstruct (DoubleGhosty port, dg-ambient); not run in the game yet.
if not defined VICTORY_AMBIENT_MARCH set "VICTORY_AMBIENT_MARCH=1"
rem the ambient stand-in eases in over this many ms after a cut (dg-ambient); not run in the game yet.
if not defined VICTORY_AMBIENT_SETTLE set "VICTORY_AMBIENT_SETTLE=250"
rem a compute draw waits its budget for its pipeline instead of being dropped (dg-pipelines); not run in the game yet.
if not defined VICTORY_PIPELINE_COMPUTE_WAIT set "VICTORY_PIPELINE_COMPUTE_WAIT=1"
rem a refused pipeline is retried in a simpler form (dg-pipelines; the review said Wine/Proton mostly); not run in the game yet.
if not defined VICTORY_PIPELINE_RESCUE set "VICTORY_PIPELINE_RESCUE=1"
rem wave64 scalar branches on a mask taken wave-wide, with per-lane retry (dg-shader); not run in the game yet.
if not defined VICTORY_SCC_WAVE set "VICTORY_SCC_WAVE=1"
rem wave64 recoveries: far-jump early-out, scalar phis, paired moves (dg-shader); not run in the game yet.
if not defined VICTORY_WAVE_RECOVER set "VICTORY_WAVE_RECOVER=1"
rem the wave-wide form as a last resort: off, its group barriers held the card 22 ms a frame (51 ms p50 with it, 26 without: d2, d3, d4 against d5).
if not defined VICTORY_WAVE_WIDE_LAST set "VICTORY_WAVE_WIDE_LAST=0"
rem the paired form of console wave64 compute: off, foliage and hair vanished with it (77 bad frames of 1000 against 3) and the card took longer (docs/findings.md, 30/11).
if not defined VICTORY_PAIRED_LANES set "VICTORY_PAIRED_LANES=0"
rem The title's fences set when a submission is sent, not when the card has run it: off, foliage, hair and ground markings vanish for a frame
rem with it (flj5-1201-0034: 0 of some 150 vanishing frames in 25 s with it off and the amplifier on; p0ab3 saw none with the memory at 1:2).
rem It was worth -1.35 ms p50 then, +0.2 p50 and +2.2 p95 of one pair of runs now. LAND_NEWER: what the title wrote over memory it uses again
rem stays when a shader's older bytes land there.
if not defined VICTORY_EARLY_SIGNAL set "VICTORY_EARLY_SIGNAL=0"
if not defined VICTORY_LAND_NEWER set "VICTORY_LAND_NEWER=1"
rem a group leaves out the copies a pass took after the title's call (-0.9 ms, 40 of 51 pairs then): off, with it some 2 vanishing frames a minute
rem are left (EARLY_SIGNAL off too; 1 in 180 s with both off, flm1, flm2); +1.5 ms p50 of one run pair (f60em). Submissions with copies at their
rem place are prepared behind the line (-0.5 ms, 35 of 51): p0ab4.
if not defined VICTORY_MARKS set "VICTORY_MARKS=0"
if not defined VICTORY_PLACED_BEHIND set "VICTORY_PLACED_BEHIND=1"
rem the spans of the heap's copies kept as slots change (-0.5, -0.1 ms, p99 -2: p0ab2, p0ab3).
if not defined VICTORY_INDEX_HEAP_SPANS set "VICTORY_INDEX_HEAP_SPANS=1"
if not defined VICTORY_PRESENT_BEHIND set "VICTORY_PRESENT_BEHIND=1"
if not defined VICTORY_SUBMIT_HIGH set "VICTORY_SUBMIT_HIGH=1"
rem the threads that translate lists run at the highest priority of the class (-0.64 and -0.59 ms, 92 and 87 pairs: cpuf2, vm1).
if not defined VICTORY_LIST_HIGH set "VICTORY_LIST_HIGH=1"
if not defined VICTORY_STEPS_LEAN set "VICTORY_STEPS_LEAN=1"
if not defined VICTORY_JOIN_QUEUES set "VICTORY_JOIN_QUEUES=1"
if not defined VICTORY_JOIN_LISTS set "VICTORY_JOIN_LISTS=96"
if not defined VICTORY_TABLE_LEAN set "VICTORY_TABLE_LEAN=1"
rem The title's own level-of-detail distance at 0.3: 0.5 was -2.95 ms against 1; 0.3 takes 1.1 ms more off the card and 1.6 off the screen's p95 (lod03 against rsc-u0c, PresentMon), with no plant or pot more absent in the video (lod03vid). 1 gives its own distance back.
if not defined VICTORY_LOD_SCALE set "VICTORY_LOD_SCALE=0.3"
if not defined VICTORY_JOIN_READS set "VICTORY_JOIN_READS=1"
rem textures of 1 MiB or more looked at again every 60 frames past the schedule (9 were stale for 400 frames); not run in the game yet.
if not defined VICTORY_RECHECK_LARGE set "VICTORY_RECHECK_LARGE=60"
rem pool blocks made ahead by a worker, not on the submitting thread (first world frame); not run in the game yet.
if not defined VICTORY_BLOCKS_AHEAD set "VICTORY_BLOCKS_AHEAD=2"
rem a pipeline is queued when a list binds it, behind every draw's own request (first world frame); not run in the game yet.
if not defined VICTORY_THIN_PIPELINE_AHEAD set "VICTORY_THIN_PIPELINE_AHEAD=1"
rem never-taken title pages copied while the load screen runs (225 MB in the first world frame); not run in the game yet.
if not defined VICTORY_PRETAKE set "VICTORY_PRETAKE=1"
rem a freshly committed streaming run is faulted in at once (94,851 page faults in a 332 ms boot freeze); not run in the game yet.
if not defined VICTORY_STREAM_PREFAULT set "VICTORY_STREAM_PREFAULT=1"
rem DLSS frame generation (fg.rs, with VICTORY_DLSS=ngx): fg1-1127-1703 showed 42.8 frames a second for 21.5 rendered in the world.
rem It takes card memory, so textures stop at 80 % of the budget (10.5 GB in use of 11.1 in that run). VICTORY_FRAME_GEN=0 turns it off.
rem VICTORY_FRAME_GEN_UI: the interface plane (3840x2160) is drawn once more at the back buffer's size on the card and that copy is
rem tagged, so the interface is not interpolated with the scene (fg2-1127-1710: the planes' warning gone, still 2.00 shown per rendered).
rem The target is 60 without frame generation, so the launcher plays it that way: the title's rate patched to 60 (three sites in
rem frame_rate.rs; 0 would take the indirect light away) and frame generation off. At the title's own 30 the frame sat on the
rem 33.3 ms tick and no cut showed (cpu4ab60-1128-0124: 30 ms median at 60). VICTORY_FRAME_GEN=1 brings frame generation back.
if not defined VICTORY_FRAME_INTERVAL_MS set "VICTORY_FRAME_INTERVAL_MS=16.667"
if not defined VICTORY_FRAME_GEN set "VICTORY_FRAME_GEN=0"
if not defined VICTORY_FRAME_GEN_UI set "VICTORY_FRAME_GEN_UI=1"
if not defined VICTORY_TEXTURE_ROOM_PERCENT set "VICTORY_TEXTURE_ROOM_PERCENT=80"
rem VICTORY_TEXTURE_MAX_DIM=2048 (off): levels over 2048 texels take no card memory; sharper textures at 4K output need it unset.
if not defined VICTORY_TITLE_PRIORITIES set "VICTORY_TITLE_PRIORITIES=0"
if not defined VICTORY_PIPELINE_BOOK set "VICTORY_PIPELINE_BOOK=1"
if not defined VICTORY_PORT_CONSTANTS set "VICTORY_PORT_CONSTANTS=0"
if not defined VICTORY_PORT_JOURNAL set "VICTORY_PORT_JOURNAL=1"
if not defined VICTORY_SLOT_BATCH set "VICTORY_SLOT_BATCH=1"
rem The write watch asks only near ranges, not the memory between them (-0.5 ms a frame, run ab4).
if not defined VICTORY_ASK_TIGHT_KB set "VICTORY_ASK_TIGHT_KB=512"
rem Refreshes: the guards go by renderer port 6, and the pool lends more threads (-1.1 and -0.9 ms a frame, run ab3).
if not defined VICTORY_PORT_GUARD set "VICTORY_PORT_GUARD=1"
if not defined VICTORY_WIDE_MORE set "VICTORY_WIDE_MORE=1"
rem The card waits for the heaps' records instead of the submitting thread (-1.1 ms median, -0.9 p90, run nv6);
rem the barriers of a list go in one call, as NVIDIA asks (-0.7 ms p90, run nv6).
if not defined VICTORY_HEAPS_ON_CARD set "VICTORY_HEAPS_ON_CARD=1"
if not defined VICTORY_JOIN_BARRIERS set "VICTORY_JOIN_BARRIERS=1"
rem Copies of title memory cut from 64 MiB blocks: loading freezes 11.3 -> 6.4 s, worst 5.4 -> 3.0 s (runs pool0/pool1);
rem costs ~1.5 GB of RAM. VICTORY_BUFFER_POOL=0 for a PC of 16 GB that pages.
if not defined VICTORY_BUFFER_POOL set "VICTORY_BUFFER_POOL=1"
rem The pass over the buffer views waits less for the slots' locks (slow makes 39 -> 26 a frame, -0.1 / -0.3 ms median, -1.5 / -1.65 p90, run mirrorab2).
if not defined VICTORY_NOTE_FAST set "VICTORY_NOTE_FAST=1"
if not defined VICTORY_MADE_SPREAD set "VICTORY_MADE_SPREAD=1"
rem The threads the submitting thread waits for (the pool of refreshes, the landing pools, the heaps' records) run at its priority (-0.9 ms median, -0.6 p90, 23 of 31 pairs, run prio-ab).
if not defined VICTORY_HELPER_PRIORITY set "VICTORY_HELPER_PRIORITY=1"
rem NVIDIA DLSS serves the title's FSR upscaler, 960x540 up to 1920x1080, straight through NGX (needs scripts/dlss/fetch.sh before the build; VICTORY_DLSS=0: the title's FSR).
rem VICTORY_DLSS=1 is the Streamline path instead (sl.interposer.dll in VICTORY_STREAMLINE_DIR; without it DLSS stays off and the title's FSR runs, some 7 ms of the frame slower).
rem A release package (target\release\PREBUILT) has no NGX linked: DLSS goes through Streamline, loaded from NVIDIA's files at run time.
if not defined VICTORY_DLSS if exist "%~dp0target\release\PREBUILT" set "VICTORY_DLSS=1"
if not defined VICTORY_DLSS set "VICTORY_DLSS=ngx"
rem Streamline (frame generation, Reflex): the copy scripts/streamline/fetch.sh put in third_party.
if not defined VICTORY_STREAMLINE_DIR if exist "%~dp0third_party\streamline\bin\x64\sl.interposer.dll" set "VICTORY_STREAMLINE_DIR=%~dp0third_party\streamline\bin\x64"
rem Where Get-NVIDIA-DLSS.cmd / setup put NVIDIA's Streamline files (a source checkout's third_party copy wins).
if not defined VICTORY_STREAMLINE_DIR if exist "%~dp0nvidia-sdk\Streamline\bin\x64\sl.interposer.dll" set "VICTORY_STREAMLINE_DIR=%~dp0nvidia-sdk\Streamline\bin\x64"
rem The loading set of the Kemerd fork (its PLAY.cmd 'fast'), on: frames over 250 ms in the first 120 s 32 -> 11 and over 100 ms 72 -> 49,
rem time spent in frames over 100 ms 25.5 -> 16.6 s, worst 3.3 s -> 3.0 / 5.0 s (runs s-base, s-fast, s-mine; one run each, a build beside each).
rem Not isolated one by one. VICTORY_DSTORAGE_PRIORITY=-1 (readers below normal) showed no effect of its own and stays off.
if not defined VICTORY_PIPELINE_WAIT_ONCE set "VICTORY_PIPELINE_WAIT_ONCE=1"
if not defined VICTORY_PIPELINE_WAIT_BACKLOG set "VICTORY_PIPELINE_WAIT_BACKLOG=64"
if not defined VICTORY_PIPELINE_SLOW_WORKERS set "VICTORY_PIPELINE_SLOW_WORKERS=8"
if not defined VICTORY_TEXTURE_LOOK_ONCE set "VICTORY_TEXTURE_LOOK_ONCE=1"
if not defined VICTORY_TEXTURE_READ_AHEAD set "VICTORY_TEXTURE_READ_AHEAD=1"
if not defined VICTORY_STAGING_NO_ZERO set "VICTORY_STAGING_NO_ZERO=1"
if not defined VICTORY_SEND_COPIED_FIND set "VICTORY_SEND_COPIED_FIND=1"
if not defined VICTORY_FILES_BUFFERED set "VICTORY_FILES_BUFFERED=1"
if not defined VICTORY_MEMORY_FRESH set "VICTORY_MEMORY_FRESH=1"
if not defined VICTORY_MEMORY_ARENAS_AHEAD set "VICTORY_MEMORY_ARENAS_AHEAD=1"
if not defined VICTORY_MEMORY_QUIET set "VICTORY_MEMORY_QUIET=1"
if not defined VICTORY_MEMORY_LAND_SENT set "VICTORY_MEMORY_LAND_SENT=1"
if not defined VICTORY_MEMORY_ASK_RUNS set "VICTORY_MEMORY_ASK_RUNS=1"
if not defined VICTORY_MEMORY_LEAN set "VICTORY_MEMORY_LEAN=1"
if not defined VICTORY_MEMORY_DIRTY set "VICTORY_MEMORY_DIRTY=1"
if not defined VICTORY_MEMORY_BUFFER_FAULTS set "VICTORY_MEMORY_BUFFER_FAULTS=1"
if not defined VICTORY_MEMORY_FAULT_PAGES set "VICTORY_MEMORY_FAULT_PAGES=40000"
if not defined VICTORY_REFRESH_PROBE_US set "VICTORY_REFRESH_PROBE_US=300"
if not defined VICTORY_DECLARE_ACROSS_LISTS set "VICTORY_DECLARE_ACROSS_LISTS=1"
if not defined VICTORY_REFRESH_PROBE_TEXTURES set "VICTORY_REFRESH_PROBE_TEXTURES=1"
rem where the time goes: lines only a diagnostics build prints
if defined diag if not defined VICTORY_REFRESH_SPLIT set "VICTORY_REFRESH_SPLIT=1"
if defined diag if not defined VICTORY_WAIT_SPLIT set "VICTORY_WAIT_SPLIT=1"
if defined diag if not defined VICTORY_DSTORAGE_STATS set "VICTORY_DSTORAGE_STATS=1"
if not defined VICTORY_PIPELINE_PIECES set "VICTORY_PIPELINE_PIECES=1"
if not defined VICTORY_PIPELINE_PIECES_REFUSE_UNTRANSLATED set "VICTORY_PIPELINE_PIECES_REFUSE_UNTRANSLATED=1"
if not defined VICTORY_PIPELINE_PIECES_ONLY set "VICTORY_PIPELINE_PIECES_ONLY=graphics"
if not defined VICTORY_REFRESH_SET set "VICTORY_REFRESH_SET=1"
if not defined VICTORY_TITLE_WRITE_RANGE set "VICTORY_TITLE_WRITE_RANGE=1"
if not defined VICTORY_UNDER_PARTS set "VICTORY_UNDER_PARTS=1"
if not defined VICTORY_SEND_THREAD set "VICTORY_SEND_THREAD=1"
if not defined VICTORY_DLSS_MODE set "VICTORY_DLSS_MODE=performance"
if defined diag if not defined VICTORY_LOG if not defined RUST_LOG set "VICTORY_LOG=info"
if not defined VICTORY_LOG if not defined RUST_LOG set "VICTORY_LOG=warn"
rem VICTORY_PRELOAD_ONLY=1: translate every shader and build the known pipelines with this start's
rem settings (they are part of the translations' key), then stop without starting the game.
rem capture.sh does it before a run whose exe or switches were not preloaded yet.
if "%VICTORY_PRELOAD_ONLY%"=="1" (
  rem the output goes to a file; a window of its own shows it as it comes (VICTORY_LOG_WINDOW=0: none)
  if not "%VICTORY_LOG_WINDOW%"=="0" start "VIctory log" powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\tail-log.ps1" -Path "%VICTORY_DATA_DIR%\last-preload.log"
  "%runner%" preload "%VICTORY_GAME_DIR%" > "%VICTORY_DATA_DIR%\last-preload.log" 2>&1
  exit /b
)
rem A start whose translator, switches, driver or exe path were not preloaded yet preloads first, in this window, and
rem then starts the game (victory preload --if-needed; the key is in the cache's pipelines\preloaded.txt). A cold start
rem after a translator change made its pipelines while it loaded, and the title's own hang watchdog ended it 59 s in
rem (the deliberate write to 0). The preload's warnings go to last-preload-auto.log. VICTORY_PRELOAD_AUTO=0: never.
if not "%VICTORY_PRELOAD_AUTO%"=="0" (
  if not exist "%VICTORY_DATA_DIR%" mkdir "%VICTORY_DATA_DIR%"
  title VIctory - preload
  call "%runner%" preload --if-needed "%VICTORY_GAME_DIR%" 2> "%VICTORY_DATA_DIR%\last-preload-auto.log"
  if errorlevel 1 echo Preload stopped (code %errorlevel%; see %VICTORY_DATA_DIR%\last-preload-auto.log^); starting with what was cached.
  title VIctory
)
rem Memory is cleaned before the game starts (scripts\clean-memory.ps1: leftovers of this exe ended,
rem working sets trimmed, the modified list written, the low-priority standby purged; the last two need
rem an elevated shell). A run that started right after a preload paged hard (base-a-1128-1329, p95 60.5 ms).
rem VICTORY_CLEAN_MEMORY=0 leaves memory alone.
if not "%VICTORY_CLEAN_MEMORY%"=="0" powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\clean-memory.ps1" -Runner "%runner%"
if defined diag (
  echo Log: %VICTORY_DATA_DIR%\last-diag.log
  if not "%VICTORY_LOG_WINDOW%"=="0" start "VIctory log" powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\tail-log.ps1" -Path "%VICTORY_DATA_DIR%\last-diag.log"
  "%runner%" run "%game_exe%" --console %VICTORY_CONSOLE% --execute 2> "%VICTORY_DATA_DIR%\last-diag.log"
) else (
  if defined VICTORY_LOG_FILE (
    if not "%VICTORY_LOG_WINDOW%"=="0" start "VIctory log" powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\tail-log.ps1" -Path "%VICTORY_LOG_FILE%"
    rem (read before this block ran; the game would open the file this shell already writes, be refused 20 times and say so)
    set "VICTORY_LOG_FILE="
    "%runner%" run "%game_exe%" --console %VICTORY_CONSOLE% --execute 2> "%VICTORY_LOG_FILE%"
  ) else (
    "%runner%" run "%game_exe%" --console %VICTORY_CONSOLE% --execute
  )
)
exit /b %errorlevel%
