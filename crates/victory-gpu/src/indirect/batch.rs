//! Clamps of many executions in one pass: the arguments of every indirect
//! execution between two points where they may change are bounded together,
//! at the first of them.
//!
//! The executions that come after it are not known yet when the pass is
//! recorded, so it reads what to clamp from a table of jobs in upload
//! memory, which the CPU goes on filling while the list is recorded: the
//! pass is as wide as the table and its threads past the count do nothing.
//! An execution that asks for a record already in the table (the title's
//! tile classes) reads the same clamped one.
//!
//! What the records charge the list's budget is as for records clamped
//! alone, times the executions that read them.

use windows::Win32::Graphics::Direct3D12::*;

use super::{Clamp, uav_barrier};
use crate::host::transition;

/// The jobs of one pass.
pub(crate) const JOBS: u32 = 256;
/// The bytes of its table in upload memory: the count, then the jobs.
pub(crate) const TABLE: u64 = 16 + 16 * JOBS as u64;
/// The bytes of a clamped record's place in the scratch buffer.
pub(crate) const SLOT: u32 = 48;
/// The draw half of an expanded mesh job follows its dispatch arguments.
pub(crate) const MESH_DRAW_OFFSET: u64 = 16;
/// The draw half of a packed expanded mesh job follows `[RootUAV(u64), Dispatch(12)]`.
pub(crate) const MESH_PACKED_DRAW_OFFSET: u64 = 24;
/// The source buffers a pass can read.
pub(crate) const SOURCES: usize = 8;
/// The most executions charged by one job: the most a record costs (2^26)
/// as often still fits 32 bits.
pub(crate) const TIMES: u32 = 31;

pub(crate) const SOURCE: &str = r#"
#define RS "SRV(t0), SRV(t1), SRV(t2), SRV(t3), SRV(t4), SRV(t5), SRV(t6), SRV(t7), SRV(t8), UAV(u0), UAV(u1)"
ByteAddressBuffer src0 : register(t0);
ByteAddressBuffer src1 : register(t1);
ByteAddressBuffer src2 : register(t2);
ByteAddressBuffer src3 : register(t3);
ByteAddressBuffer src4 : register(t4);
ByteAddressBuffer src5 : register(t5);
ByteAddressBuffer src6 : register(t6);
ByteAddressBuffer src7 : register(t7);
// Header (16 bytes): job count, mesh scratch GPU VA lo/hi, mesh scratch capacity in 256B blocks.
// Per job: source (bits 0-3), kind (4-7), words (8-11) and executions (16-31);
// the record's offset in the source; its place in the scratch buffer; for a
// mesh pair, vertices per group (low 16 bits) and groups/blocks (high 16 bits).
ByteAddressBuffer jobs : register(t8);
RWByteAddressBuffer dst_args : register(u0);
RWByteAddressBuffer budget : register(u1);
static const uint BUDGET = 1u << 27;
static const uint GROUPS = 1u << 20;
groupshared uint costs[256];
groupshared uint fits[256];
groupshared uint mesh_need_blocks[256];
groupshared uint mesh_offset_blocks[256];
groupshared uint mesh_wave_reset[256];
groupshared uint largest_asked;
groupshared uint all_asked;
uint load(uint source, uint at) {
    switch (source) {
    case 0: return src0.Load(at);
    case 1: return src1.Load(at);
    case 2: return src2.Load(at);
    case 3: return src3.Load(at);
    case 4: return src4.Load(at);
    case 5: return src5.Load(at);
    case 6: return src6.Load(at);
    default: return src7.Load(at);
    }
}
[RootSignature(RS)]
[numthreads(256, 1, 1)]
void main(uint3 id : SV_DispatchThreadID, uint gi : SV_GroupIndex) {
    uint4 hdr = jobs.Load4(0);
    uint count = hdr.x;
    bool active = id.x < count;
    uint4 job = uint4(0, 0, 0, 0);
    uint record[5] = {0, 0, 0, 0, 0};
    uint cost = 0;
    uint asked = 0;
    uint kind = 0;
    uint words = 0;
    uint need_blocks = 0;
    uint wave_reset = 0;
    if (gi == 0) {
        largest_asked = 0;
        all_asked = 0;
    }
    // As the clamp of one execution (`super::SOURCE`) bounds them.
    if (active) {
        job = jobs.Load4(16 + id.x * 16);
        kind = (job.x >> 4) & 15;
        words = min((job.x >> 8) & 15, 5);
        for (uint w = 0; w < words; w++) {
            record[w] = load(job.x & 15, job.y + w * 4);
        }
        if (kind <= 1) {
            if (record[0] >= 1u << 23) {
                record[0] = 0;
                record[1] = 0;
            }
            record[1] = min(record[1], (1u << 26) / max(record[0], 1u));
            cost = record[0] * record[1];
        } else if (kind == 2) {
            uint3 g = uint3(record[0], record[1], record[2]);
            g = min(g, uint3(g.x <= WIDEST ? WIDEST : 65535u, 65535u, 65535u));
            if ((g.y != 0 && g.x > GROUPS / g.y) || (g.z != 0 && g.x * g.y > GROUPS / g.z)) {
                g = uint3(0, 0, 0);
            }
            cost = g.x * g.y * g.z * 64u;
            record[0] = g.x;
            record[1] = g.y;
            record[2] = g.z;
        } else {
            if (record[0] > 65535u) {
                record[0] = 0;
                record[1] = 0;
                record[2] = 0;
            }
            asked = record[0];
            record[1] = min(record[1], 1u);
            record[2] = min(record[2], 1u);
            uint instances = record[0] * record[1] * record[2];
            if (kind == 11 && instances > (job.w >> 16)) {
                uint was;
                budget.InterlockedAdd(20, job.x >> 16, was);
                record[0] = 0;
            } else if (kind == 12) {
                wave_reset = job.x >> 16;
                uint gblocks = job.w >> 16;
                need_blocks = (instances > 0 && gblocks > 0)
                    ? ((instances <= 0xffffffffu / gblocks) ? (instances * gblocks) : 0xffffffffu)
                    : 0u;
            }
            cost = record[0] * record[1] * record[2] * 128u;
        }
        cost *= (kind == 12) ? 1u : (job.x >> 16);
    }
    costs[gi] = cost;
    mesh_need_blocks[gi] = need_blocks;
    mesh_wave_reset[gi] = wave_reset;
    GroupMemoryBarrierWithGroupSync();
    if (active && kind > 2) {
        uint was;
        InterlockedMax(largest_asked, asked, was);
        InterlockedAdd(all_asked, min(asked, 1u << 24), was);
    }
    uint first = id.x - gi;
    uint n = count > first ? min(256u, count - first) : 0u;
    if (gi == 0 && n > 0) {
        uint before;
        budget.InterlockedOr(0, 0, before);
        [allow_uav_condition]
        while (before < BUDGET) {
            uint next = before;
            for (uint j = 0; j < n; j++) {
                uint c = costs[j];
                if (c > 0 && next < BUDGET) {
                    next = (BUDGET - next < c) ? (REST ? BUDGET : next) : (next + c);
                }
            }
            if (next == before) break;
            uint prev;
            budget.InterlockedCompareExchange(0, before, next, prev);
            if (prev == before) break;
            before = prev;
        }
        uint at = before;
        uint refused = 0;
        uint biggest = 0;
        for (uint k = 0; k < n; k++) {
            uint c = costs[k];
            uint fit = 1;
            if (c > 0) {
                fit = (at < BUDGET && BUDGET - at >= c) ? 1u : 0u;
                at = (at >= BUDGET || BUDGET - at < c) ? (REST ? BUDGET : at) : (at + c);
                refused += 1 - fit;
                biggest = max(biggest, c);
            }
            fits[k] = fit;
        }
        uint cursor = 0;
        uint packed_overflow = 0;
        for (uint k = 0; k < n; k++) {
            if (mesh_wave_reset[k] != 0) {
                cursor = 0;
            }
            uint nb = mesh_need_blocks[k];
            if (nb > 0 && fits[k] != 0) {
                if (nb <= hdr.w && cursor <= hdr.w - nb) {
                    mesh_offset_blocks[k] = cursor;
                    cursor += nb;
                } else {
                    fits[k] = 0;
                    mesh_offset_blocks[k] = 0;
                    packed_overflow += 1;
                }
            } else {
                mesh_offset_blocks[k] = 0;
            }
        }
        if (packed_overflow > 0) {
            uint told;
            budget.InterlockedAdd(20, packed_overflow, told);
        }
        // Diagnostics: the records that run empty for want of budget, and
        // the largest cost there was (small ones are not told).
        uint told;
        if (refused > 0) {
            budget.InterlockedAdd(12, refused, told);
        }
        if (biggest >= (1u << 22)) {
            budget.InterlockedMax(16, biggest, told);
        }
    }
    GroupMemoryBarrierWithGroupSync();
    if (gi == 0 && n > 0 && all_asked > 0) {
        uint was;
        budget.InterlockedMax(4, largest_asked, was);
        budget.InterlockedAdd(8, all_asked, was);
    }
    if (!active) {
        return;
    }
    if (fits[gi] == 0) {
        record[0] = 0;
        record[1] = 0;
        if (kind > 1) {
            record[2] = 0;
        }
    }
    if (kind == 12) {
        uint instances = record[0] * record[1] * record[2];
        uint ob = mesh_offset_blocks[gi];
        uint off_lo = ob << 8;
        uint off_hi = ob >> 24;
        uint addr_lo = hdr.y + off_lo;
        uint carry = (addr_lo < hdr.y) ? 1u : 0u;
        uint addr_hi = hdr.z + off_hi + carry;
        if (instances != 0) {
            uint was;
            budget.InterlockedAdd(24, instances, was);
        }
        dst_args.Store4(job.z + 0, uint4(addr_lo, addr_hi, record[0], record[1]));
        dst_args.Store(job.z + 16, record[2]);
        dst_args.Store4(job.z + 24, uint4(addr_lo, addr_hi, job.w & 65535u, instances));
        dst_args.Store2(job.z + 40, uint2(0, 0));
    } else {
        for (uint s = 0; s < words; s++) {
            dst_args.Store(job.z + s * 4, record[s]);
        }
        if (kind == 11 || kind == 13) {
            uint instances = record[0] * record[1] * record[2];
            if (instances != 0) {
                uint was;
                budget.InterlockedAdd(24, instances * (job.x >> 16), was);
            }
            dst_args.Store4(job.z + 16, uint4(job.w & 65535u, instances, 0, 0));
        }
    }
}
"#;

/// The words of a record of `kind` (PC argument numbering).
pub(crate) fn words(kind: u32) -> Option<u32> {
    super::min_stride(kind).map(|bytes| bytes / 4)
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(crate) enum Record {
    Standard(u32),
    MeshPair { vertices: u16, groups: u16 },
    MeshPacked { vertices: u16, group_blocks: u16, wave_reset: bool },
    MeshCorner { vertices: u16 },
}

impl From<u32> for Record {
    fn from(kind: u32) -> Self {
        Self::Standard(kind)
    }
}

impl Record {
    pub(crate) fn kind(self) -> u32 {
        match self {
            Self::Standard(kind) => kind,
            Self::MeshPair { .. } => 11,
            Self::MeshPacked { .. } => 12,
            Self::MeshCorner { .. } => 13,
        }
    }

    fn words(self) -> Option<u32> {
        match self {
            Self::Standard(kind) => words(kind),
            Self::MeshPair { .. } | Self::MeshPacked { .. } | Self::MeshCorner { .. } => Some(3),
        }
    }

    fn extra(self) -> u32 {
        match self {
            Self::Standard(_) => 0,
            Self::MeshPair { vertices, groups } => u32::from(vertices) | u32::from(groups) << 16,
            Self::MeshPacked { vertices, group_blocks, .. } => u32::from(vertices) | u32::from(group_blocks) << 16,
            Self::MeshCorner { vertices } => u32::from(vertices),
        }
    }
}

/// A job's first word.
#[cfg(any(test, feature = "diagnostics"))]
pub(crate) fn job(source: u32, kind: u32, times: u32) -> u32 {
    pack(source, kind, words(kind).unwrap_or(0), times)
}

fn pack(source: u32, kind: u32, words: u32, times: u32) -> u32 {
    source | (kind << 4) | (words << 8) | (times << 16)
}

/// The jobs of a pass as the CPU fills them ([`SOURCE`]), and where it
/// keeps which record is where.
#[derive(Default)]
pub(crate) struct Table {
    /// The table in upload memory ([`TABLE`] bytes).
    at: usize,
    /// The place of the first clamped record in the scratch buffer.
    base: u32,
    /// The host copies it can read, by number ([`crate::shadow::Shadow::id`];
    /// 0: none).
    sources: [u64; SOURCES],
    /// How many executions each job is charged for so far.
    times: Vec<u32>,
    /// The job of a record (source, offset, kind).
    known: std::collections::HashMap<(u32, u32, Record), u32>,
    mesh_scratch_set: bool,
}

impl Table {
    /// A table at `at`, with no job yet.
    ///
    /// # Safety
    /// `at` is [`TABLE`] bytes of mapped upload memory, 4-byte aligned, that
    /// live until the list that reads them is recorded and is not run
    /// before.
    pub(crate) unsafe fn new(at: *mut u8, base: u32, sources: [u64; SOURCES]) -> Table {
        // SAFETY: the caller's.
        unsafe {
            let hdr = at.cast::<u32>();
            for k in 0..4 {
                hdr.add(k).write_volatile(0);
            }
        }
        Table { at: at as usize, base, sources, ..Table::default() }
    }

    /// Sets the shared mesh expansion scratch buffer `(gpu, capacity_bytes)` for
    /// [`Record::MeshPacked`] jobs in this batch.
    pub(crate) fn set_mesh_scratch(&mut self, gpu: u64, capacity_bytes: u64) {
        let table = self.at as *mut u32;
        let blocks = (capacity_bytes >> 8).min(u64::from(u32::MAX)) as u32;
        // SAFETY: `self.at` is mapped upload memory of [`TABLE`] bytes; words 1..4 are header.
        unsafe {
            table.add(1).write_volatile(gpu as u32);
            table.add(2).write_volatile((gpu >> 32) as u32);
            table.add(3).write_volatile(blocks);
        }
        self.mesh_scratch_set = true;
    }

    /// The place in the scratch buffer of the record of `kind` at `offset`
    /// of the host copy `id`, once the pass has run: a job of it is added if
    /// there is none. `None` if the pass cannot read that copy or has no
    /// room for another job.
    pub(crate) fn place(&mut self, id: u64, offset: u64, record: impl Into<Record>) -> Option<u64> {
        let record = record.into();
        let words = record.words()?;
        let source = self.sources.iter().position(|&s| s == id)? as u32;
        let offset = u32::try_from(offset).ok().filter(|o| o.is_multiple_of(4))?;
        offset.checked_add(words * 4)?;
        let key = (source, offset, record);
        let table = self.at as *mut u32;
        let place = |i: u32| u64::from(self.base + i * SLOT);
        let dedup = !matches!(record, Record::MeshPacked { .. });
        if dedup
            && let Some(&i) = self.known.get(&key)
            && self.times[i as usize] < TIMES
        {
            self.times[i as usize] += 1;
            // SAFETY: the job's own word of the table ([`Table::new`]).
            unsafe {
                table.add(4 + 4 * i as usize)
                    .write_volatile(pack(source, record.kind(), words, self.times[i as usize]));
            }
            return Some(place(i));
        }
        let i = self.times.len() as u32;
        if i == JOBS {
            return None;
        }
        let times = match record {
            Record::MeshPacked { wave_reset, .. } => u32::from(wave_reset),
            _ => 1,
        };
        self.times.push(1);
        if dedup {
            self.known.insert(key, i);
        }
        // SAFETY: inside the table: fewer than [`JOBS`] jobs before it.
        unsafe {
            let to = table.add(4 + 4 * i as usize);
            to.write_volatile(pack(source, record.kind(), words, times));
            to.add(1).write_volatile(offset);
            to.add(2).write_volatile(self.base + i * SLOT);
            to.add(3).write_volatile(record.extra());
            table.write_volatile(i + 1);
        }
        Some(place(i))
    }
}

/// Records the pass over the table at `jobs` (a host address) into `dst`,
/// which is in state `before` and left in `INDIRECT_ARGUMENT`: after every
/// earlier shader write (the title's argument passes), before what reads
/// the clamped records.
pub(super) fn record(
    c: &Clamp,
    l: &ID3D12GraphicsCommandList,
    (dst, before): (&ID3D12Resource, D3D12_RESOURCE_STATES),
    budget: u64,
    sources: [u64; SOURCES],
    jobs: u64,
) {
    let pre = [
        uav_barrier(),
        transition(dst, before, D3D12_RESOURCE_STATE_UNORDERED_ACCESS),
    ];
    let after = transition(
        dst,
        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT,
    );
    // SAFETY: an open list; our root signature and pipeline; live buffers:
    // the sources and the table are read in the common state (promoted).
    unsafe {
        l.ResourceBarrier(&pre);
        l.SetComputeRootSignature(&c.root);
        l.SetPipelineState(&c.pso);
        for (i, source) in sources.into_iter().enumerate() {
            l.SetComputeRootShaderResourceView(i as u32, source);
        }
        l.SetComputeRootShaderResourceView(SOURCES as u32, jobs);
        l.SetComputeRootUnorderedAccessView(SOURCES as u32 + 1, dst.GetGPUVirtualAddress());
        l.SetComputeRootUnorderedAccessView(SOURCES as u32 + 2, budget);
        l.Dispatch(JOBS.div_ceil(256), 1, 1);
        // Nothing else the pass writes is read before the next full wait
        // (the budget, by the next pass): only the records have to be there.
        l.ResourceBarrier(&[after]);
    }
}
