# A visual fault: find the pass, then check it against a reference

A wrong picture (dark room, slabs in the air, a mirror showing the sky, a
checkerboard, rainbow skin, a texture that flickers) is almost never in an
error log: the frame "succeeds". Do not guess from a screenshot and do not
toggle switches until one looks better. Work down this chain, and write
down at each step what was measured and what is inferred:

1. **Record the frame.** A diagnostics build with
   `VICTORY_RECORD=<folder> VICTORY_RECORD_AT=<s>` (or the `go` file) in a
   capture run at the scene; check that `frame.bin` exists
   (`docs/replay.md`). Captures reach the start cell and the canteen in
   their measure window.
2. **Name the pass.** `victory replay <capture> --pixel x,y --of WxH` on a
   bad pixel names the command that last wrote it and its program. Then
   `--skip-shader <program>` shows whether that pass makes the fault.
3. **Check what it reads.** `--slots`, `--flow` and `--images` list the
   views the pass binds. Check each layout, format and swizzle mode against
   an independent texture-layout reference kept outside the tree, and check whether the pass reads something a skipped or
   refused pass should have written (`pipeline/make.rs` leaves out
   ray-tracing passes on purpose when the BVH builder is off).
4. **Check how it was translated.** Compare our DXIL with an independent translation
   of the console program, made by a tool kept outside the tree.
   Look first at the ops the field notes name as risky: implicit-LOD
   sampling in compute, quad reads without helper lanes, `s_pack_*_b16`,
   `POS_FIXED_PT`, ray queries and wave ops.
5. **Fix where the value is produced**, behind a switch, with a test that
   uses constructed bytes. Check the result in the same recorded frame with
   replay before a game run. A screenshot of one frame is weak evidence for a
   fault that comes and goes.

A reference tool is run from outside the tree. Its headers, docs and
binaries never enter the repository; write what it taught in your own words.
