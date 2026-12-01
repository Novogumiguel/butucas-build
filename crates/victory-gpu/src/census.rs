//! A census of what shaders are bound to that lies in the PC's memory, for
//! the diagnostics build only (one run says which of the knobs that move
//! bytes onto the card, `VICTORY_WINDOWS_BAR_MB`, `VICTORY_SCRATCH_BAR_MB`,
//! `VICTORY_CARD_BUFFERS_MB`, `VICTORY_CARD_BUFFERS_MIN_KB`,
//! `VICTORY_CARD_WINDOWS_MB`, is worth turning).
//!
//! Where the bytes are when this runs: the title's memory, a host copy of
//! ours in the PC's memory, a window in card memory the CPU maps, a copy
//! with a card side, or an upload chunk. Nothing here moves a byte: it adds
//! up what the code already holds, in two ways.
//!
//! - Views: every buffer range a draw's or a dispatch's descriptor brings up
//!   to date (`draw::readable_now`), by kind (shader, unordered, constant),
//!   by the side of the copy a shader reads it from, by size class and by
//!   shader stage. A range counts once per list and epoch where the title
//!   asks for it again (`VICTORY_READY_VIEWS`), so these are the bytes the
//!   lists name, not the bytes shaders read: a shader may read a part of a
//!   range, or one range many times. The pass over the view heaps (bindless
//!   reads) is counted apart, stage "heap", as it looks at slots.
//! - Scratch: the bytes lists take from their upload chunks (constants,
//!   fills, indirect arguments, rectangles), by calling place, and whether
//!   the chunk was in the PC's memory or in card memory the CPU maps
//!   (`VICTORY_SCRATCH_BAR_MB`).
//!
//! Every counter is a relaxed atomic added to by any thread; the periodic
//! line (`copystat::log`) takes them and divides by the frames.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use victory_shader::native::ResourceType;

/// Kinds of view: shader, unordered, constant, other.
const KINDS: usize = 4;
/// Sides a copy is read from (see `Shadow::side`).
const SIDES: usize = 5;
const SIDE_NAMES: [&str; SIDES] = ["in place (bus)", "BAR window", "card side", "PC window (bus)", "PC buffer (bus)"];
/// Size classes of a range: under 1 KiB, 4, 16, 64, 256 KiB, 1 MiB, 4 MiB, more.
const CLASSES: usize = 8;
const CLASS_NAMES: [&str; CLASSES] = ["<1K", "<4K", "<16K", "<64K", "<256K", "<1M", "<4M", ">=4M"];
/// Stages: none known, heap pass, compute, vertex, pixel, mesh, other.
const STAGES: usize = 7;
const STAGE_NAMES: [&str; STAGES] = ["?", "heap", "compute", "vertex", "pixel", "mesh", "other"];
const KIND_NAMES: [&str; KINDS] = ["srv", "uav", "cbv", "other"];

const CELLS: usize = KINDS * SIDES * CLASSES * STAGES;
/// Per cell: ranges, bytes.
static VIEWS: [[AtomicU64; 2]; CELLS] = [const { [const { AtomicU64::new(0) }; 2] }; CELLS];

thread_local! {
    /// The stage of the shader whose tables are walked, set by `draw`.
    static STAGE: Cell<usize> = const { Cell::new(0) };
}

/// The stage whose tables are walked now (`""` ends it).
pub(crate) fn set_stage(stage: &'static str) {
    STAGE.set(match stage {
        "" => 0,
        "compute" => 2,
        "vertex" => 3,
        "pixel" => 4,
        "mesh" | "amplification" => 5,
        _ => 6,
    });
}

fn class_of(len: u64) -> usize {
    match len {
        0..1024 => 0,
        1024..4096 => 1,
        4096..16384 => 2,
        16384..65536 => 3,
        65536..262144 => 4,
        262144..1048576 => 5,
        1048576..4194304 => 6,
        _ => 7,
    }
}

fn kind_of(kind: Option<ResourceType>) -> usize {
    match kind {
        Some(ResourceType::Srv) => 0,
        Some(ResourceType::Uav) => 1,
        Some(ResourceType::Cbv) => 2,
        _ => 3,
    }
}

fn add_view(kind: usize, side: usize, len: u64, stage: usize) {
    let cell = ((kind * SIDES + side) * CLASSES + class_of(len)) * STAGES + stage;
    VIEWS[cell][0].fetch_add(1, Relaxed);
    VIEWS[cell][1].fetch_add(len, Relaxed);
}

/// A draw's or dispatch's view of `len` bytes of `copy`, brought up to date.
pub(crate) fn view(kind: ResourceType, copy: &crate::shadow::Shadow, len: u64) {
    add_view(kind_of(Some(kind)), copy.side(), len, STAGE.get());
}

/// A slot of a view heap the pass over the heaps found, of `copy`.
pub(crate) fn heap_view(kind: Option<ResourceType>, copy: &crate::shadow::Shadow, len: u64) {
    add_view(kind_of(kind), copy.side(), len, 1);
}

/// Per calling place: calls, bytes in the PC's memory, bytes in card memory.
static SCRATCH: Mutex<Option<HashMap<(&'static str, u32), [u64; 3]>>> = Mutex::new(None);

/// A list took `len` bytes of scratch; `card` says whether the chunk is in
/// card memory the CPU maps.
pub(crate) fn scratch(at: &'static std::panic::Location<'static>, len: u64, card: bool) {
    let mut map = SCRATCH.lock().unwrap_or_else(|e| e.into_inner());
    let e = map.get_or_insert_with(HashMap::new).entry((at.file(), at.line())).or_insert([0; 3]);
    e[0] += 1;
    e[if card { 2 } else { 1 }] += len;
}

/// The periodic lines, per frame, counters reset.
pub(crate) fn log(frames: f64) {
    let mb = |v: u64| v as f64 / 1e6 / frames;
    let mut rows: Vec<(usize, u64, u64)> = Vec::new();
    let mut by_side = [[0u64; 2]; SIDES];
    let mut by_kind = [[0u64; 2]; KINDS];
    let mut by_stage = [[0u64; 2]; STAGES];
    let mut by_class = [[0u64; 2]; CLASSES];
    for (cell, v) in VIEWS.iter().enumerate() {
        let (n, b) = (v[0].swap(0, Relaxed), v[1].swap(0, Relaxed));
        if n == 0 {
            continue;
        }
        let stage = cell % STAGES;
        let class = cell / STAGES % CLASSES;
        let side = cell / STAGES / CLASSES % SIDES;
        let kind = cell / STAGES / CLASSES / SIDES;
        by_side[side][0] += n;
        by_side[side][1] += b;
        by_kind[kind][0] += n;
        by_kind[kind][1] += b;
        by_stage[stage][0] += n;
        by_stage[stage][1] += b;
        by_class[class][0] += n;
        by_class[class][1] += b;
        // Over the bus: in place, PC windows, PC buffers.
        if matches!(side, 0 | 3 | 4) {
            rows.push((cell, n, b));
        }
    }
    let show = |names: &[&str], t: &[[u64; 2]]| {
        names
            .iter()
            .zip(t)
            .filter(|(_, v)| v[0] > 0)
            .map(|(name, v)| format!("{name} {:.1} MB in {:.0}", mb(v[1]), v[0] as f64 / frames))
            .collect::<Vec<_>>()
            .join(", ")
    };
    tracing::info!(
        "bus census per frame (ranges the lists name, not bytes read; VICTORY_READY_VIEWS dedupes): by side: {}; by kind: {}; by stage: {}; by size: {}",
        show(&SIDE_NAMES, &by_side),
        show(&KIND_NAMES, &by_kind),
        show(&STAGE_NAMES, &by_stage),
        show(&CLASS_NAMES, &by_class),
    );
    rows.sort_by_key(|r| std::cmp::Reverse(r.2));
    for (cell, n, b) in rows.into_iter().take(14) {
        let stage = cell % STAGES;
        let class = cell / STAGES % CLASSES;
        let side = cell / STAGES / CLASSES % SIDES;
        let kind = cell / STAGES / CLASSES / SIDES;
        tracing::info!(
            "  bus census, read over the bus: {:.2} MB in {:.0} ranges a frame: {} {} {} {}",
            mb(b),
            n as f64 / frames,
            KIND_NAMES[kind],
            STAGE_NAMES[stage],
            SIDE_NAMES[side],
            CLASS_NAMES[class],
        );
    }
    let taken = SCRATCH.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap_or_default();
    let (mut pc, mut card) = (0, 0);
    let mut places: Vec<_> = taken.into_iter().collect();
    for (_, v) in &places {
        pc += v[1];
        card += v[2];
    }
    places.sort_by_key(|(_, v)| std::cmp::Reverse(v[1] + v[2]));
    tracing::info!(
        "scratch census per frame: {:.1} MB in upload memory (read over the bus), {:.1} MB in card memory the CPU maps (VICTORY_SCRATCH_BAR_MB)",
        mb(pc),
        mb(card),
    );
    for ((file, line), v) in places.into_iter().take(8) {
        tracing::info!(
            "  scratch census: {:.2} MB PC, {:.2} MB card in {:.0} takes a frame, taken at {}:{}",
            mb(v[1]),
            mb(v[2]),
            v[0] as f64 / frames,
            file.rsplit(['\\', '/']).next().unwrap_or(file),
            line,
        );
    }
}
