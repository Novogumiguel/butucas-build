//! `VICTORY_CARD_BURN_US=<us>` (diagnostics builds; off by default, joins
//! `VICTORY_AB`): a probe of whether the card has room in the frame, never a
//! setting to play with. Once per title frame a dispatch that only counts,
//! over enough groups to fill every unit of the card, goes on the queue our
//! lists run on (`Host::queue`) and runs about that many microseconds (3000
//! when the variable is not set and `VICTORY_AB` names it). An in-run A/B then
//! says what card time costs the frame: if 3 ms more of the card move the
//! median 2 ms or more, the card is already a wall and CPU-side designs lose
//! their worth; under 1 ms, it has room, and the frame waits on something else.
//!
//! The length is not known ahead: the loop count is set from what the card
//! took for the last ones, by their own timestamps, and the fastest per-loop
//! time seen is kept (a dispatch that ran beside the title's work only took
//! longer). What the dispatches took is in [`line`].
//!
//! Where the bytes are: a 256-byte buffer on the card that the dispatch
//! writes to only if a count comes out at one value, so nothing crosses the
//! bus but the two timestamps a dispatch. The work is made on a thread of its
//! own (`victory-card-burn`) the first time the switch is on; the title's
//! present thread only bumps a count and wakes it.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use super::stall;

/// Counts, over and over, `loops` times a thread; the store is there so the
/// count is not thrown away, and it never happens in practice.
const SPIN: &str = r#"
#define RS "UAV(u0), RootConstants(num32BitConstants=1, b0)"
RWByteAddressBuffer sum : register(u0);
cbuffer Burn : register(b0) { uint loops; };
[RootSignature(RS)]
[numthreads(256, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    uint x = id.x;
    [loop] for (uint i = 0; i < loops; i++) x = x * 1664525u + 1013904223u;
    if (x == 0x9e3779b9u) sum.Store((id.x & 63u) * 4u, x);
}
"#;

/// Groups of 256 a dispatch: some 262,000 threads, more than any card of
/// ours keeps resident at once, so every unit has its share.
const GROUPS: u32 = 1024;

/// The microseconds asked for now, 0 when off.
fn wanted_us() -> u64 {
    const NAME: &str = "VICTORY_CARD_BURN_US";
    static ASKED: std::sync::OnceLock<(u64, Option<u32>)> = std::sync::OnceLock::new();
    let (us, bit) = *ASKED.get_or_init(|| {
        let bit = crate::ab::bit(NAME);
        let given = crate::switch::parsed::<u64>(NAME);
        let us = match (given, bit) {
            (Some(us), _) => us,
            (None, Some(_)) => 3000,
            (None, None) => 0,
        };
        (us.min(30_000), bit)
    });
    match bit {
        Some(bit) if !crate::ab::on(bit) => 0,
        _ => us,
    }
}

/// Title frames presented, for the thread to follow.
static FRAMES: Mutex<u64> = Mutex::new(0);
static FRAME: Condvar = Condvar::new();

/// Since the last [`line`]: [0] dispatches sent, [1] frames none was sent in
/// because the last two had not run yet, [2] their card time by their stamps
/// in nanoseconds, [3] how many of them had stamps, [4] the loop count last
/// asked for.
static COUNTS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

/// The title presented a frame (on its present thread, diagnostics builds).
pub(crate) fn frame() {
    if wanted_us() == 0 {
        return;
    }
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new().name("victory-card-burn".into()).spawn(|| {
            let Some(host) = crate::host::host() else {
                return;
            };
            if let Err(e) = run(&host.device, host.queue()) {
                tracing::warn!(error = %e, id = "E-GPU-HOST-BURN-CARD-BURNT-VICTORY-CARD", "the card is not burnt (VICTORY_CARD_BURN_US)");
            }
        });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, id = "E-GPU-HOST-BURN-CARD-BURN-THREAD-STARTED", "the card-burn thread was not started (VICTORY_CARD_BURN_US)");
        }
    });
    *FRAMES.lock().unwrap_or_else(|e| e.into_inner()) += 1;
    FRAME.notify_one();
}

/// The loop count for `us` microseconds at `ns_per_loop`, within bounds a
/// dispatch of a few microseconds to a few tens of milliseconds keeps to.
fn loops_for(us: u64, ns_per_loop: f64) -> u32 {
    ((us as f64 * 1e3 / ns_per_loop.max(1e-3)) as u64).clamp(16, 50_000_000) as u32
}

fn run(device: &ID3D12Device, queue: &ID3D12CommandQueue) -> windows::core::Result<()> {
    let code = super::compile(SPIN, windows::core::s!("main"), windows::core::s!("cs_5_1"))?;
    let stamps = stall::Stamps::make(device, queue, D3D12_COMMAND_LIST_TYPE_DIRECT, 2);
    // SAFETY: plain object creation; the code lives through the calls and
    // the root signature is inside it. Two allocators and lists, each reset
    // only once the fence says its last dispatch has run; every object they
    // name lives as long as the thread, which never ends while it can send.
    unsafe {
        let root: ID3D12RootSignature = device.CreateRootSignature(0, &code)?;
        let pso: ID3D12PipelineState = device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::transmute_copy(&root),
            CS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: code.as_ptr().cast(),
                BytecodeLength: code.len(),
            },
            ..Default::default()
        })?;
        let mut sum: Option<ID3D12Resource> = None;
        device.CreateCommittedResource(
            &D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_DEFAULT,
                ..Default::default()
            },
            D3D12_HEAP_FLAG_NONE,
            &D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: 256,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                ..Default::default()
            },
            D3D12_RESOURCE_STATE_COMMON,
            None,
            &mut sum,
        )?;
        let sum = sum.ok_or_else(windows::core::Error::empty)?;
        let allocators = [
            device.CreateCommandAllocator::<ID3D12CommandAllocator>(D3D12_COMMAND_LIST_TYPE_DIRECT)?,
            device.CreateCommandAllocator::<ID3D12CommandAllocator>(D3D12_COMMAND_LIST_TYPE_DIRECT)?,
        ];
        let mut lists = Vec::with_capacity(2);
        for allocator in &allocators {
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, allocator, &pso)?;
            list.Close()?;
            lists.push(list);
        }
        let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
        tracing::info!(stamped = stamps.is_some(), "the card is burnt once a frame on our lists' queue (VICTORY_CARD_BURN_US)");
        // The fastest per-loop time seen; a first guess of 15 ns (a card of
        // some 7,000 lanes at 2.5 GHz, two operations a loop) until stamps say.
        let (mut ns_per_loop, mut measured) = (15.0f64, false);
        // Loops of the dispatch in each slot, for its stamps.
        let mut slot_loops = [0u32; 2];
        let (mut value, mut seen) = (0u64, 0u64);
        loop {
            {
                let mut frames = FRAMES.lock().unwrap_or_else(|e| e.into_inner());
                while *frames == seen {
                    frames = FRAME.wait_timeout(frames, Duration::from_millis(100)).unwrap_or_else(|e| e.into_inner()).0;
                }
                seen = *frames;
            }
            let us = wanted_us();
            if us == 0 {
                continue;
            }
            let at = (value % 2) as usize;
            // The dispatch sent from this slot before signalled `value - 1`.
            if value >= 2 && fence.GetCompletedValue() + 1 < value {
                COUNTS[1].fetch_add(1, Ordering::Relaxed);
                continue;
            }
            if value >= 2
                && let Some((began, ended)) = stamps.as_ref().and_then(|s| s.ran(at as u32))
            {
                let ns = (ended - began) as f64 * 1e3 / stall::ticks_per_us();
                COUNTS[2].fetch_add(ns as u64, Ordering::Relaxed);
                COUNTS[3].fetch_add(1, Ordering::Relaxed);
                if slot_loops[at] > 0 && ns > 0.0 {
                    let per = ns / f64::from(slot_loops[at]);
                    // The first stamps replace the guess; later ones only
                    // make it faster.
                    ns_per_loop = if measured { ns_per_loop.min(per) } else { per };
                    measured = true;
                }
            }
            let loops = loops_for(us, ns_per_loop);
            let list = &lists[at];
            allocators[at].Reset()?;
            list.Reset(&allocators[at], &pso)?;
            list.SetComputeRootSignature(&root);
            list.SetComputeRootUnorderedAccessView(0, sum.GetGPUVirtualAddress());
            list.SetComputeRoot32BitConstant(1, loops, 0);
            if let Some(stamps) = &stamps {
                stamps.begin(list, at as u32);
            }
            list.Dispatch(GROUPS, 1, 1);
            if let Some(stamps) = &stamps {
                stamps.end(list, at as u32);
            }
            list.Close()?;
            queue.ExecuteCommandLists(&[Some(list.cast::<ID3D12CommandList>()?)]);
            value += 1;
            queue.Signal(&fence, value)?;
            slot_loops[at] = loops;
            COUNTS[0].fetch_add(1, Ordering::Relaxed);
            COUNTS[4].store(u64::from(loops), Ordering::Relaxed);
        }
    }
}

/// [`COUNTS`], per frame, for the frame line; nothing when nothing was sent.
pub(crate) fn line(frames: f64) {
    let c: [u64; 5] = std::array::from_fn(|i| if i == 4 { COUNTS[i].load(Ordering::Relaxed) } else { COUNTS[i].swap(0, Ordering::Relaxed) });
    if c[0] + c[1] == 0 {
        return;
    }
    let frames = frames.max(1.0);
    let mean_us = if c[3] > 0 { c[2] as f64 / 1e3 / c[3] as f64 } else { 0.0 };
    tracing::info!(
        "the card burnt (VICTORY_CARD_BURN_US={}): {:.2} dispatches a frame, {:.2} frames left out with the last two not run, \
         {mean_us:.0} us on the card each by their stamps ({} stamped), {} loops a thread",
        wanted_us(),
        c[0] as f64 / frames,
        c[1] as f64 / frames,
        c[3],
        c[4],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_loop_count_follows_the_time_asked_for_within_bounds() {
        assert_eq!(loops_for(3000, 15.0), 200_000);
        assert_eq!(loops_for(0, 15.0), 16);
        assert_eq!(loops_for(30_000, 1e-9), 50_000_000);
    }
}
