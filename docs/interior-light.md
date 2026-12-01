# Interior light without the title's ray tracing

Rays off (`VICTORY_BVH_BUILDER` unset), a room by day. What the picture shows,
which pass makes it, and the switch that acts on it. Every switch here is read
once at load, off unless said, and lives in `crates/victory-gpu/src/ambient.rs`
(doc comment at the top). Nothing below was run in the game: the values are
where to begin, not measured.

## Symptom, pass, switch

| Symptom | Pass (program of the title) | Switch |
|---|---|---|
| Floors and furniture rims blue-white, glass and TV panels white, mirror full of sky | the ray-miss program writes the sky's light (10 to 30) for every reflection ray that found nothing, half the picture's size | `VICTORY_AMBIENT_SPECULAR=1` puts an estimate along the reflected direction right after it. Where the variant has no depth of the picture in its tables (the one known the ray-miss program has a 1x1 dummy) it is left alone, unless `VICTORY_AMBIENT_SPECULAR_NODEPTH=1` holds it to `VICTORY_AMBIENT_SPECULAR_CAP` (3) times the luma of the room's slow mean, hue kept, NaN zeroed |
| Glass still white after the above | the same program's alpha layer (first root constant 1); its depth is of what lies behind the glass | `VICTORY_AMBIENT_SPECULAR_ALPHA=2` holds the layer to the same bound, replaces nothing. `=1` estimates it (dark patches on water seen once). Water stays untouched |
| Walls and ceiling near black | the probe temporal resolve program leaves nothing indoors; the estimate (`raise`) knows only light that is on screen, plus 0.2 of the room's mean | `VICTORY_AMBIENT_ROOM=<share>`: surfaces get at least that share of the room's slow mean (per channel, before `VICTORY_AMBIENT` and the creases' shade). `VICTORY_AMBIENT_BACK` is a share of the *local* mean and does not lift a corner far from every lit surface |
| Room too bright near pale surfaces, blown out | the estimate's own light comes back through the next frame's radiance (`level / (1 - level * albedo)`; at 1.5 and pale walls it runs away) | `VICTORY_AMBIENT_ONCE=1` counts the title's own bounce only |
| Window and air blown out, brown veil | air froxels (the local-light air accumulation program) and the in-scatter marched along rays (the classified gather programs then the classified raymarch reconstruction program) lit by probes that hold open sky | `VICTORY_AMBIENT_AIR`, `VICTORY_AMBIENT_MARCH` (both on in the launcher) |
| White specks with short streaks in the air and on blinds | hypothesis: the volume transparent surfaces and particles are lit through, the transparent gather-and-shade programs (writes a scattering and a transmittance 3D image; its sky-cube samples are open sky indoors) | `VICTORY_AMBIENT_PROBES=<multiple>` holds the scattering image to that multiple of the light around, as the air is held (try the air's 1.5). Not proven to be the cause: see the recipe |
| Dark spots or NaN in the picture | none of the stand-in's own passes can make one (checked: every division has a floor, `pack` clamps, the images it reads back are tested); the title's volumes can | NaN and infinity are zeroed in the air, the march, the probes' volume and the reflected light |

How a reflected-light bound compares with an exterior: the room's mean is of
what visible surfaces send out, sky included, so outdoors it is near the sky's
level and a multiple of 3 hardly touches it. Inside it is 0.01 to 0.3.

## Order to try (one at a time, same room, same spot)

1. `VICTORY_AMBIENT_SPECULAR=1` (the launcher does not set it). Judge floors, mirror.
2. `VICTORY_AMBIENT_SPECULAR_NODEPTH=1`, then `VICTORY_AMBIENT_SPECULAR_ALPHA=2`. Judge floor, glass, TV. If the glass is now grey, raise `VICTORY_AMBIENT_SPECULAR_CAP` to 5.
3. `VICTORY_AMBIENT_ONCE=1`. Judge brightness near pale surfaces and windows.
4. `VICTORY_AMBIENT_ROOM=0.35` (0.2 is what a black pixel already got; under that the switch changes nothing, over 0.6 flattens the room). Judge walls and ceiling, then a night scene and an exterior, which must not move.
5. `VICTORY_AMBIENT_BACK` 0.5 to 0.7 if faces turned away from the light are silhouettes.
6. `VICTORY_AMBIENT_PROBES=1.5` only if specks remain after 1 to 4, and confirm with the recipe that the program writes them.
7. Leave `VICTORY_AMBIENT_V2` and `VICTORY_AMBIENT_MOST` as they are: V2 alone did not lift a far corner (the floor of step 4 is the room-wide version of it), and `MOST` only bounds the title's own leftover light, which is already tied to the frame's typical multiple (`VICTORY_AMBIENT_TRUST`).

The first time each kind of reflection dispatch comes, the log has one line at
warn level, "reflections stand-in status (not an error)", with the settings:
`Ran` an estimate was put in, `Bound` the light was held to the room's mean,
`Water` a layer left alone, `NotReady` no light kept yet or another image,
`NoDepth` a variant left as written. A line for the probes comes the same way.
If none of them is in the log, the stand-in did not follow any dispatch.

## Record and replay (outside the tree, diagnostics build)

```
cargo build --locked --profile diag -p victory --features diagnostics
bash scripts/capture/visual-bug.sh arm luz        # prints how to play with the recorder armed
bash scripts/capture/visual-bug.sh go luz         # with the room on screen and still
bash scripts/capture/visual-bug.sh check luz
bash scripts/capture/visual-bug.sh look luz       # replay.png: pick X,Y of a speck, a floor texel, a wall texel
bash scripts/capture/visual-bug.sh all luz X,Y    # which commands write it, then the shaders whose removal removes it
```

Reading the output for a speck: if the pixel's last writer is a particle or
transparent pass and `skip` of the transparent gather-and-shade programs removes it, the
probes' volume is the cause and `VICTORY_AMBIENT_PROBES` is the fix; a NaN or
infinite texel names its producer instead. For the floor: the last writers of
the reflection image should be the ray-miss program (sky) and the screen-space reflection resolve program
(screen-space hits); `skip` of the first shows how much of the floor is sky.
Compare the same pixels with each switch on, in the same recorded frame, before
any run in the game.
