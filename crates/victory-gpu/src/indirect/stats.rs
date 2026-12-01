//! Native mesh pipeline statistics, independent of the title's query stubs.
//!
//! VICTORY_MESH_STATS=1 (diagnostics only, startup-only, default off) shares
//! INDIRECT_TRACE's filters, go file, recording window and present/fence domain.
//! Every matching physical mesh call gets one query, including a merged run.
//! Results aggregate by PSO and recording; neither per-frame sampling nor the
//! argument snapshot quota applies. Begin/End/Resolve can perturb GPU timing.
//!
//! One process-wide heap and 3.5 MiB READBACK serve Direct lists only. A slot
//! belongs to its recording until reset/discard AND its latest fence retires.
//! No wait is introduced. Replays overwrite the same slots: only the latest
//! completed buffer is read, with ambiguity and lost executions made explicit.
//! VICTORY_MESH_STATS_OPS=1 additionally reports individual completed queries,
//! capped at 65,536 rows per process. It adds no GPU commands or readback.
//! Ordinals identify filtered physical calls within one recording, not objects.
//! Aggregate coverage records explicitly count missing operation reports.
//!
//! MSPrimitives counts the host shader's output contract, not visible geometry;
//! this translator can declare maxima and emit degenerate primitives.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::core::Interface;

use crate::host::{HostList, host, two_queues};
use crate::pipeline::host::HostPipeline;

mod model;
pub(crate) use model::Operation;
use model::{Calls, Landing, Progress, Receipt, Slots, Totals, resolve_ranges};

const RESULTS: u32 = 32_768;
const RESULT_BYTES: usize = 14 * size_of::<u64>();
const READBACK_BYTES: usize = RESULTS as usize * RESULT_BYTES;
const GROUPS: usize = 8_192;
const OPERATION_REPORTS: usize = 65_536;
static OPERATION_BUDGET: Budget = Budget::new(OPERATION_REPORTS);
static OPERATION_LIMIT_NOTICE: std::sync::Once = std::sync::Once::new();
const NAME_BYTES: usize = 1_024;
const SHADER_BYTES: usize = 512;
const NO_BACKING: u32 = 1;
const NO_SLOT: u32 = 2;
const NO_GROUP: u32 = 4;
const INCOMPLETE: u32 = 8;
const MAP_FAILED: u32 = 16;
const REUSED: u32 = 32;

fn operation_reporting() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_MESH_STATS_OPS").as_deref() == Ok("1"))
}

pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        if std::env::var("VICTORY_MESH_STATS").as_deref() != Ok("1") {
            return false;
        }
        if !super::trace::enabled() {
            tracing::warn!(
                reason = "trace_disabled",
                id = "E-GPU-INDIRECT-STATS-UNAVAILABLE",
                "mesh statistics require INDIRECT_TRACE's filters, trigger and present boundaries"
            );
            return false;
        }
        true
    })
}

fn prefix(text: &str, limit: usize) -> &str {
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[derive(Clone)]
pub(crate) struct Identity {
    pso: usize,
    name: String,
    shaders: String,
    truncated: bool,
}

impl Identity {
    fn of(pipeline: &HostPipeline) -> Self {
        let name = prefix(&pipeline.name, NAME_BYTES).to_owned();
        let mut shaders = String::new();
        let mut truncated = name.len() != pipeline.name.len();
        for stage in &pipeline.stages {
            let next = format!("{}:{};", stage.shader.stage, stage.shader.hash);
            let part = prefix(&next, SHADER_BYTES - shaders.len());
            shaders.push_str(part);
            if part.len() != next.len() {
                truncated = true;
                break;
            }
        }
        Self {
            pso: pipeline.pso.as_raw() as usize,
            name,
            shaders,
            truncated,
        }
    }
}

/// A held call must retain its identity before its physical emission; the
/// recording window is checked when that run actually reaches ExecuteIndirect.
pub(crate) fn held(pipeline: &HostPipeline, kind: u32) -> Option<Identity> {
    (kind == D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH.0 as u32
        && enabled()
        && super::trace::stats_matches(pipeline))
    .then(|| Identity::of(pipeline))
}

pub(crate) fn begin(
    list: &HostList,
    pipeline: &HostPipeline,
    operation: Operation,
) -> Option<Ticket> {
    if !enabled() {
        return None;
    }
    let frame = crate::queue::presented() + 1;
    if !super::trace::stats_active(frame) || !super::trace::stats_matches(pipeline) {
        return None;
    }
    list.begin_mesh_stats(
        pipeline.pso.as_raw() as usize,
        || Identity::of(pipeline),
        operation,
        frame,
    )
}

pub(crate) fn begin_held(
    list: &HostList,
    identity: Option<&Identity>,
    records: u32,
) -> Option<Ticket> {
    let identity = identity?;
    let frame = crate::queue::presented() + 1;
    if !super::trace::stats_active(frame) {
        return None;
    }
    list.begin_mesh_stats(
        identity.pso,
        || identity.clone(),
        Operation::Indirect {
            records,
            counted: false,
            merged: records > 1,
        },
        frame,
    )
}

struct Backing {
    heap: ID3D12QueryHeap,
    back: ID3D12Resource,
    culled: &'static str,
}
// SAFETY: D3D12 heap/resource interfaces are free-threaded. The allocator gives
// recordings disjoint slots, and CPU reads require their latest retirement fence.
unsafe impl Send for Backing {}
// SAFETY: the backing is immutable; the slot allocator and recording locks
// synchronize ownership and accesses to each query and readback byte range.
unsafe impl Sync for Backing {}

fn make_backing() -> Option<Backing> {
    let device = &host()?.device;
    let mut options9 = D3D12_FEATURE_DATA_D3D12_OPTIONS9::default();
    let mut options12 = D3D12_FEATURE_DATA_D3D12_OPTIONS12::default();
    // SAFETY: correctly sized writable feature structures on our live device.
    let (support, culled) = unsafe {
        let support = device
            .CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS9,
                (&raw mut options9).cast(),
                size_of_val(&options9) as u32,
            )
            .is_ok()
            && options9.MeshShaderPipelineStatsSupported.as_bool();
        let culled = if device
            .CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS12,
                (&raw mut options12).cast(),
                size_of_val(&options12) as u32,
            )
            .is_err()
        {
            "unknown"
        } else {
            match options12.MSPrimitivesPipelineStatisticIncludesCulledPrimitives {
                D3D12_TRI_STATE_TRUE => "true",
                D3D12_TRI_STATE_FALSE => "false",
                _ => "unknown",
            }
        };
        (support, culled)
    };
    tracing::warn!(
        supported = support,
        ms_primitives_include_culled = culled,
        query_slots = RESULTS,
        readback_bytes = READBACK_BYTES,
        metadata_groups = GROUPS,
        operation_reporting = operation_reporting(),
        operation_report_limit = OPERATION_REPORTS,
        operation_schema = 1,
        name_bytes_per_group = NAME_BYTES,
        shader_bytes_per_group = SHADER_BYTES,
        id = "E-GPU-INDIRECT-STATS-SUPPORT",
        "native mesh statistics capability and limits; query-heap driver memory and logging are additional"
    );
    if !support {
        tracing::warn!(
            reason = "options9_unsupported",
            id = "E-GPU-INDIRECT-STATS-UNAVAILABLE",
            "mesh pipeline statistics unavailable; matching calls remain coverage gaps"
        );
        return None;
    }
    let mut heap = None;
    let mut back = None;
    let props = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_READBACK,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: READBACK_BYTES as u64,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    // SAFETY: plain creation with validated constants. READBACK_BYTES is already
    // a multiple of 64 KiB, so this committed buffer does not round up per list.
    let result = unsafe {
        device
            .CreateQueryHeap(
                &D3D12_QUERY_HEAP_DESC {
                    Type: D3D12_QUERY_HEAP_TYPE_PIPELINE_STATISTICS1,
                    Count: RESULTS,
                    NodeMask: 0,
                },
                &mut heap,
            )
            .and_then(|()| {
                device.CreateCommittedResource(
                    &props,
                    D3D12_HEAP_FLAG_NONE,
                    &desc,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    None,
                    &mut back,
                )
            })
    };
    if let Err(error) = result {
        tracing::warn!(%error, reason = "allocation_failed", id = "E-GPU-INDIRECT-STATS-UNAVAILABLE",
            "mesh statistics backing unavailable; matching calls remain coverage gaps");
        return None;
    }
    Some(Backing {
        heap: heap?,
        back: back?,
        culled,
    })
}

fn backing() -> Option<&'static Backing> {
    static BACKING: OnceLock<Option<Backing>> = OnceLock::new();
    BACKING.get_or_init(make_backing).as_ref()
}

struct Pending {
    slots: Vec<u32>,
    progress: Progress,
    fence: Option<ID3D12Fence>,
}
// SAFETY: the retained D3D12 fence is free-threaded; the slots stay quarantined
// until its completed value covers the last submission, and are moved once.
unsafe impl Send for Pending {}

impl Pending {
    fn ready(&self) -> bool {
        // SAFETY: a retained live fence; device removal is never completion.
        let complete = self
            .fence
            .as_ref()
            .map_or(0, |fence| unsafe { fence.GetCompletedValue() });
        self.progress.releasable(complete)
    }
}

struct Pool {
    slots: Slots,
    pending: Vec<Pending>,
}
static POOL: Mutex<Pool> = Mutex::new(Pool {
    slots: Slots::new(),
    pending: Vec::new(),
});

fn reap() {
    let pending = std::mem::take(&mut POOL.lock().unwrap_or_else(|e| e.into_inner()).pending);
    if pending.is_empty() {
        return;
    }
    // Driver calls stay outside the allocator lock. A concurrent reserve sees
    // these slots as occupied until they are returned below.
    let (ready, pending): (Vec<_>, Vec<_>) = pending.into_iter().partition(Pending::ready);
    let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
    for retired in ready {
        pool.slots.release(retired.slots);
    }
    pool.pending.extend(pending);
}

struct Reservation {
    backing: &'static Backing,
    slot: Option<u32>,
}
impl Drop for Reservation {
    fn drop(&mut self) {
        if let Some(slot) = self.slot.take() {
            POOL.lock()
                .unwrap_or_else(|e| e.into_inner())
                .slots
                .release([slot]);
        }
    }
}

pub(crate) struct Prepared {
    reservation: Option<Reservation>,
    gap: u32,
}

/// Allocation and feature checks happen before taking the recording's lock.
pub(crate) fn prepare(engine: two_queues::Engine) -> Prepared {
    if engine != two_queues::Engine::Direct {
        return Prepared {
            reservation: None,
            gap: NO_BACKING,
        };
    }
    let Some(backing) = backing() else {
        return Prepared {
            reservation: None,
            gap: NO_BACKING,
        };
    };
    reap();
    let slot = POOL
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .slots
        .take(RESULTS);
    Prepared {
        reservation: slot.map(|slot| Reservation {
            backing,
            slot: Some(slot),
        }),
        gap: if slot.is_none() { NO_SLOT } else { 0 },
    }
}

struct Budget {
    live: AtomicUsize,
    limit: usize,
}
impl Budget {
    const fn new(limit: usize) -> Self {
        Self {
            live: AtomicUsize::new(0),
            limit,
        }
    }
    fn take(&self) -> bool {
        self.live
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                if n < self.limit { Some(n + 1) } else { None }
            })
            .is_ok()
    }
    fn release(&self) {
        self.live.fetch_sub(1, Ordering::Relaxed);
    }
}
static METADATA: Budget = Budget::new(GROUPS);
struct Metadata;
impl Drop for Metadata {
    fn drop(&mut self) {
        METADATA.release();
    }
}

struct Group {
    _lease: Metadata,
    identity: Identity,
    calls: Calls,
    first_frame: u64,
    last_frame: u64,
    gaps: u32,
}

struct Query {
    slot: u32,
    group: usize,
    ended: bool,
    physical_ordinal: u64,
    pso_ordinal: u64,
    record_frame: u64,
    operation: Operation,
}

fn read_queries(
    queries: &[Query],
    totals: &mut [Totals],
    mut read: impl FnMut(u32) -> [u64; 14],
    mut observe: impl FnMut(&Query, &[u64; 14]),
) {
    for query in queries.iter().filter(|q| q.ended) {
        let words = read(query.slot);
        totals[query.group].add(words);
        observe(query, &words);
    }
}

pub(crate) struct Ticket(usize);

#[derive(Default)]
pub(crate) struct Recording {
    list: usize,
    serial: u64,
    groups: Vec<Group>,
    queries: Vec<Query>,
    calls: u64,
    unattributed: u64,
    first_unattributed_pso: usize,
    closed: bool,
    backing: Option<&'static Backing>,
    progress: Progress,
    fence: Option<ID3D12Fence>,
}

impl Recording {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn begin(
        &mut self,
        list: &ID3D12GraphicsCommandList,
        serial: u64,
        pso: usize,
        identity: impl FnOnce() -> Identity,
        operation: Operation,
        frame: u64,
        mut prepared: Prepared,
    ) -> Option<Ticket> {
        self.list = list.as_raw() as usize;
        self.serial = serial;
        self.calls += 1;
        let group = match self.groups.iter().position(|g| g.identity.pso == pso) {
            Some(index) => index,
            None if METADATA.take() => {
                let lease = Metadata;
                self.groups.push(Group {
                    _lease: lease,
                    identity: identity(),
                    calls: Calls::default(),
                    first_frame: frame,
                    last_frame: frame,
                    gaps: 0,
                });
                self.groups.len() - 1
            }
            None => {
                self.unattributed += 1;
                if self.first_unattributed_pso == 0 {
                    self.first_unattributed_pso = pso;
                }
                return None;
            }
        };
        let row = &mut self.groups[group];
        row.calls.add(operation);
        row.first_frame = row.first_frame.min(frame);
        row.last_frame = row.last_frame.max(frame);
        row.gaps |= prepared.gap;
        if self.closed {
            row.gaps |= INCOMPLETE;
            return None;
        }
        let reservation = prepared.reservation.as_mut()?;
        let slot = reservation.slot.take()?;
        self.backing = Some(reservation.backing);
        let ticket = Ticket(self.queries.len());
        self.queries.push(Query {
            slot,
            group,
            ended: false,
            physical_ordinal: self.calls,
            pso_ordinal: row.calls.physical,
            record_frame: frame,
            operation,
        });
        // SAFETY: the open Direct list owns this exclusive initialized heap slot.
        // Its matching End is recorded immediately after the physical mesh call.
        unsafe {
            list.BeginQuery(
                &reservation.backing.heap,
                D3D12_QUERY_TYPE_PIPELINE_STATISTICS1,
                slot,
            )
        };
        Some(ticket)
    }

    pub(crate) fn end(&mut self, list: &ID3D12GraphicsCommandList, ticket: Ticket) {
        let query = &mut self.queries[ticket.0];
        debug_assert!(!query.ended);
        let backing = self.backing.expect("a query keeps its backing");
        // SAFETY: this list began this query, and the physical command is now
        // recorded. Ticket is consumed, so there is exactly one matching End.
        unsafe {
            list.EndQuery(
                &backing.heap,
                D3D12_QUERY_TYPE_PIPELINE_STATISTICS1,
                query.slot,
            )
        };
        query.ended = true;
    }

    pub(crate) fn close(&mut self, list: &ID3D12GraphicsCommandList) {
        if self.closed {
            return;
        }
        self.closed = true;
        let Some(backing) = self.backing else { return };
        for query in &self.queries {
            if !query.ended {
                self.groups[query.group].gaps |= INCOMPLETE;
            }
        }
        for (first, count) in resolve_ranges(self.queries.iter().map(|q| (q.slot, q.ended))) {
            // SAFETY: only queries with Begin AND End enter the range; all belong
            // to this recording. The persistent destination is COPY_DEST, and
            // each 112-byte record starts at an 8-byte-aligned in-bounds offset.
            unsafe {
                list.ResolveQueryData(
                    &backing.heap,
                    D3D12_QUERY_TYPE_PIPELINE_STATISTICS1,
                    first,
                    count,
                    &backing.back,
                    u64::from(first) * RESULT_BYTES as u64,
                )
            };
        }
    }

    pub(crate) fn submitted(&mut self, value: u64, fence: &ID3D12Fence) {
        if self.calls == 0 {
            return;
        }
        self.progress.submit(fence.as_raw() as usize, value);
        self.fence = Some(fence.clone());
    }

    pub(crate) fn land(&mut self, fence: &ID3D12Fence) {
        if self.calls == 0 {
            return;
        }
        // SAFETY: the caller holds Deferred across this check and the Map below.
        // Every submission announces its fence under that same lock first.
        let complete = unsafe { fence.GetCompletedValue() };
        let receipt = match self.progress.landing(fence.as_raw() as usize, complete) {
            Landing::Nothing | Landing::Waiting => return,
            Landing::Gap(reason) => {
                self.gap(reason);
                self.progress.acknowledge();
                return;
            }
            Landing::Read(receipt) => receipt,
        };
        if !self.closed {
            self.gap("recording_not_resolved");
            self.progress.acknowledge();
            return;
        }
        let report_operations = operation_reporting();
        let mut operation_reports = vec![0u64; self.groups.len()];
        let values = match self.read_with(|query, words| {
            if !report_operations {
                return;
            }
            if OPERATION_BUDGET.take() {
                operation_reports[query.group] += 1;
                self.report_operation(query, words, receipt);
            } else {
                OPERATION_LIMIT_NOTICE.call_once(|| {
                    tracing::warn!(
                        operation_report_limit = OPERATION_REPORTS,
                        trace_epoch = super::trace::stats_epoch(),
                        id = "E-GPU-INDIRECT-OP-LIMIT",
                        "operation report quota exhausted; aggregate statistics continue; coverage counts the omitted rows"
                    );
                });
            }
        }) {
            Ok(values) => Some(values),
            Err(error) => {
                tracing::warn!(recording = self.serial, %error,
                    id = "E-GPU-INDIRECT-STATS-GAP", "mesh statistics readback unavailable");
                None
            }
        };
        for (index, group) in self.groups.iter().enumerate() {
            let value = values.as_ref().map(|v| &v[index]);
            let measured = value.map_or(0, |v| v.queries);
            let gaps = group.gaps
                | if receipt.reused { REUSED } else { 0 }
                | if values.is_none() { MAP_FAILED } else { 0 };
            tracing::warn!(recording = self.serial, list = format_args!("{:#x}", self.list),
                pso = format_args!("{:#x}", group.identity.pso), pipeline = %group.identity.name,
                shaders = %group.identity.shaders, identity_truncated = group.identity.truncated,
                record_frame_first = group.first_frame, record_frame_last = group.last_frame,
                submitted_execution = receipt.execution, unobserved_executions = receipt.missing_executions,
                recording_reused = receipt.reused, replay_ambiguous = receipt.reused,
                fence = self.progress.last_fence, retirement_fence = format_args!("{:#x}", self.progress.domain),
                trace_epoch = super::trace::stats_epoch(), physical_calls = group.calls.physical,
                direct_calls = group.calls.direct, indirect_calls = group.calls.indirect,
                merged_runs = group.calls.merged, counted_calls = group.calls.counted,
                requested_records_upper_bound = group.calls.requested_records, direct_groups = group.calls.direct_groups,
                measured_calls = measured, missing_calls = group.calls.physical - measured,
                operation_reporting = report_operations,
                operation_reports = operation_reports[index],
                operation_reports_missing = if report_operations { measured - operation_reports[index] } else { 0 },
                complete = measured == group.calls.physical && gaps == 0, gap_mask = gaps,
                id = "E-GPU-INDIRECT-STATS-COVERAGE",
                "physical mesh calls for this PSO/recording; a merged run is one query; replay losses are not multiplied");
            if let Some(value) = value
                && value.queries != 0
            {
                let words = &value.words;
                tracing::warn!(
                    recording = self.serial,
                    list = format_args!("{:#x}", self.list),
                    pso = format_args!("{:#x}", group.identity.pso),
                    submitted_execution = receipt.execution,
                    fence = self.progress.last_fence,
                    retirement_fence = format_args!("{:#x}", self.progress.domain),
                    trace_epoch = super::trace::stats_epoch(),
                    replay_ambiguous = receipt.reused,
                    measured_calls = value.queries,
                    overflow = value.overflow,
                    ia_vertices = words[0],
                    ia_primitives = words[1],
                    vs_invocations = words[2],
                    gs_invocations = words[3],
                    gs_primitives = words[4],
                    clipper_invocations = words[5],
                    clipper_primitives = words[6],
                    ps_invocations = words[7],
                    hs_invocations = words[8],
                    ds_invocations = words[9],
                    cs_invocations = words[10],
                    as_invocations = words[11],
                    ms_invocations = words[12],
                    ms_primitives = words[13],
                    ms_primitives_include_culled = self.backing.map_or("unknown", |b| b.culled),
                    id = "E-GPU-INDIRECT-STATS-RESULT",
                    "latest completed native query buffer, aggregated once; MSPrimitives is not visible geometry"
                );
            }
        }
        if self.unattributed != 0 {
            tracing::warn!(
                recording = self.serial,
                list = format_args!("{:#x}", self.list),
                missing_calls = self.unattributed,
                first_missing_pso = format_args!("{:#x}", self.first_unattributed_pso),
                gap_mask = NO_GROUP,
                reason = "metadata_capacity",
                submitted_execution = receipt.execution,
                fence = self.progress.last_fence,
                retirement_fence = format_args!("{:#x}", self.progress.domain),
                id = "E-GPU-INDIRECT-STATS-GAP",
                "mesh calls lacked metadata slots; their PSO attribution is incomplete"
            );
        }
        self.progress.acknowledge();
    }

    fn report_operation(&self, query: &Query, words: &[u64; 14], receipt: Receipt) {
        let group = &self.groups[query.group];
        let (command, direct_groups, requested_records, counted, merged) = match query.operation {
            Operation::Direct(groups) => ("DispatchMesh", Some(groups), None, false, false),
            Operation::Indirect {
                records,
                counted,
                merged,
            } => ("ExecuteIndirect", None, Some(records), counted, merged),
        };
        tracing::warn!(
            operation_schema = 1,
            recording = self.serial,
            list = format_args!("{:#x}", self.list),
            pso = format_args!("{:#x}", group.identity.pso),
            physical_ordinal = query.physical_ordinal,
            pso_ordinal = query.pso_ordinal,
            query_slot = query.slot,
            record_frame = query.record_frame,
            command,
            direct_groups = ?direct_groups,
            requested_records_upper_bound = ?requested_records,
            counted,
            merged,
            submitted_execution = receipt.execution,
            unobserved_executions = receipt.missing_executions,
            recording_reused = receipt.reused,
            replay_ambiguous = receipt.reused,
            fence = self.progress.last_fence,
            retirement_fence = format_args!("{:#x}", self.progress.domain),
            trace_epoch = super::trace::stats_epoch(),
            group_gap_mask = group.gaps,
            counter_saturated = words.contains(&u64::MAX),
            raw14 = ?words,
            ms_primitives_include_culled = self.backing.map_or("unknown", |b| b.culled),
            id = "E-GPU-INDIRECT-OP-RESULT",
            "one completed physical mesh query; requires matching aggregate coverage; ordinals do not identify title objects"
        );
    }

    #[cfg(test)]
    fn read(&self) -> Result<Vec<Totals>, String> {
        self.read_with(|_, _| {})
    }

    fn read_with(&self, observe: impl FnMut(&Query, &[u64; 14])) -> Result<Vec<Totals>, String> {
        let mut values = vec![Totals::default(); self.groups.len()];
        let Some(backing) = self.backing else {
            return Ok(values);
        };
        let mut bounds = self
            .queries
            .iter()
            .filter(|q| q.ended)
            .map(|q| q.slot as usize);
        let Some(first) = bounds.next() else {
            return Ok(values);
        };
        let (lo, hi) = bounds.fold((first, first), |(lo, hi), slot| {
            (lo.min(slot), hi.max(slot))
        });
        let range = D3D12_RANGE {
            Begin: lo * RESULT_BYTES,
            End: (hi + 1) * RESULT_BYTES,
        };
        let mut data = std::ptr::null_mut();
        // SAFETY: latest submission retired under Deferred. Only this recording's
        // disjoint completed records are read; gaps in the Map hint may belong to
        // other lists but are never dereferenced by the CPU.
        unsafe { backing.back.Map(0, Some(&range), Some(&mut data)) }.map_err(|e| e.to_string())?;
        let mapped = Mapped(&backing.back);
        if data.is_null() {
            return Err("Map returned a null pointer".into());
        }
        read_queries(
            &self.queries,
            &mut values,
            |slot| {
                // SAFETY: read_queries visits only completed exclusive slots;
                // the latest fence retired under Deferred before this Map.
                unsafe {
                    std::ptr::read_unaligned(
                        data.cast::<u8>()
                            .add(slot as usize * RESULT_BYTES)
                            .cast::<[u64; 14]>(),
                    )
                }
            },
            observe,
        );
        drop(mapped);
        Ok(values)
    }

    fn gap(&self, reason: &'static str) {
        tracing::warn!(
            reason,
            recording = self.serial,
            list = format_args!("{:#x}", self.list),
            submitted_executions = self.progress.submitted,
            unobserved_executions = self.progress.submitted - self.progress.reported,
            last_fence = self.progress.last_fence,
            retirement_fence = format_args!("{:#x}", self.progress.domain),
            recorded_physical_calls = self.calls,
            id = "E-GPU-INDIRECT-STATS-GAP",
            "native mesh statistics unavailable; no numeric result is attributed"
        );
    }
}

struct Mapped<'a>(&'a ID3D12Resource);
impl Drop for Mapped<'_> {
    fn drop(&mut self) {
        // SAFETY: this guard follows a successful Map; the CPU wrote no bytes.
        unsafe { self.0.Unmap(0, Some(&D3D12_RANGE::default())) };
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        if self.calls != 0 && self.progress.submitted == 0 {
            self.gap("discarded_without_submission");
        } else if self.progress.submitted != self.progress.reported {
            self.gap("discarded_before_report");
        }
        if self.queries.is_empty() {
            return;
        }
        let pending = Pending {
            slots: self.queries.iter().map(|q| q.slot).collect(),
            progress: std::mem::take(&mut self.progress),
            fence: self.fence.take(),
        };
        // Reporting never frees a slot: the closed list may execute again.
        // Drop occurs only at reset/discard. Unexpected early discard leaves the
        // slots quarantined until its latest fence, without waiting or mapping.
        let ready = pending.ready();
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        if ready {
            pool.slots.release(pending.slots);
        } else {
            pool.pending.push(pending);
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod ops_tests;

#[cfg(test)]
pub(crate) mod hardware;
