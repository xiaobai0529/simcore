//! `Kanata` v0004 Superscalar Pipeline Trace Exporter & Validator (`Konata` Compatible).
//!
//! Emits cycle-accurate instruction stage transitions (`IF`, `ID`, `EX`, `MEM`, `WB`),
//! stall/bubble stage annotations, register wakeup dependencies, and commit/flush records
//! adhering strictly to Ryota Shioya's **`Kanata\t0004`** plain-text specification so traces
//! open directly in the open-source **Konata** superscalar pipeline visualizer.

use std::collections::BTreeMap;
use std::fmt;
use std::fmt::Write as _;

/// Mandatory first-line header of a standard Kanata version 0004 trace file.
pub const KANATA_HEADER_V0004: &str = "Kanata\t0004";

/// Canonical RISC-V pipeline stages visualized as distinct color bands in Konata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PipelineStage {
    /// Instruction Fetch (`IF`).
    If,
    /// Instruction Decode & Register Read (`ID`).
    Id,
    /// Execute / ALU / Branch Resolution (`EX`).
    Ex,
    /// Data Memory / Cache / TLB Access (`MEM`).
    Mem,
    /// Register Writeback / Commit (`WB`).
    Wb,
    /// Custom superscalar/out-of-order sub-stage (e.g. `"RN"`, `"IS"`, `"STALL"`).
    Custom(String),
}

impl PipelineStage {
    /// Returns the short stage token written to `S` / `E` Kanata records.
    pub fn as_str(&self) -> &str {
        match self {
            Self::If => "IF",
            Self::Id => "ID",
            Self::Ex => "EX",
            Self::Mem => "MEM",
            Self::Wb => "WB",
            Self::Custom(s) => s.as_str(),
        }
    }
}

impl fmt::Display for PipelineStage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Complete 5-stage lifecycle summary of an instruction for post-retirement batch export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KanataInstructionLifecycle {
    /// Simulator-assigned global instruction sequence number (`sim_id`).
    pub sim_id: u64,
    /// Hardware thread / Hart ID (`tid`).
    pub thread_id: u32,
    /// Architectural instruction address (`pc`).
    pub pc: u64,
    /// Human-readable disassembly string displayed in Konata's left label pane.
    pub disasm: String,
    /// Entry cycle of `IF` stage.
    pub if_cycle: u64,
    /// Entry cycle of `ID` stage (`None` if squashed during `IF`).
    pub id_cycle: Option<u64>,
    /// Entry cycle of `EX` stage (`None` if squashed before `EX`).
    pub ex_cycle: Option<u64>,
    /// Entry cycle of `MEM` stage (`None` if squashed before `MEM`).
    pub mem_cycle: Option<u64>,
    /// Entry cycle of `WB` stage (`None` if squashed before `WB`).
    pub wb_cycle: Option<u64>,
    /// Final completion (retire or flush) cycle.
    pub end_cycle: u64,
    /// Whether the instruction was squashed/flushed (`true` -> `R ... 1`) rather than retired (`0`).
    pub flushed: bool,
    /// Optional stall/flush diagnostic note rendered on mouseover & stage overlay.
    pub annotation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RawKanataBody {
    /// `I\t<in_file_id>\t<sim_id>\t<thread_id>`
    InsnStart {
        id: u64,
        sim_id: u64,
        thread_id: u32,
    },
    /// `L\t<in_file_id>\t<label_type>\t<text>`
    Label {
        id: u64,
        label_type: u8,
        text: String,
    },
    /// `S\t<in_file_id>\t<lane_id>\t<stage>`
    StageStart {
        id: u64,
        lane: u32,
        stage: String,
    },
    /// `E\t<in_file_id>\t<lane_id>\t<stage>`
    StageEnd {
        id: u64,
        lane: u32,
        stage: String,
    },
    /// `W\t<consumer_id>\t<producer_id>\t<dep_type>`
    Wakeup {
        consumer_id: u64,
        producer_id: u64,
        dep_type: u8,
    },
    /// `R\t<in_file_id>\t<retire_id>\t<is_flush>`
    Retire {
        id: u64,
        retire_id: u64,
        flushed: bool,
    },
}

#[derive(Debug, Clone)]
struct ScheduledEvent {
    cycle: u64,
    seq: u64,
    body: RawKanataBody,
}

/// Cycle-accurate `Kanata\t0004` pipeline trace builder and exporter.
#[derive(Debug, Clone)]
pub struct KanataExporter {
    next_in_file_id: u64,
    next_retire_id: u64,
    next_seq: u64,
    active_stage: BTreeMap<(u64, u32), String>,
    events: Vec<ScheduledEvent>,
}

impl Default for KanataExporter {
    fn default() -> Self {
        Self::new()
    }
}

impl KanataExporter {
    /// Creates an empty [`KanataExporter`].
    pub fn new() -> Self {
        Self {
            next_in_file_id: 0,
            next_retire_id: 0,
            next_seq: 0,
            active_stage: BTreeMap::new(),
            events: Vec::new(),
        }
    }

    fn push_event(&mut self, cycle: u64, body: RawKanataBody) {
        let seq = self.next_seq;
        self.next_seq += 1;
        self.events.push(ScheduledEvent { cycle, seq, body });
    }

    #[inline]
    fn sanitize_tab(s: &str) -> String {
        s.replace(['\t', '\r', '\n'], " ")
    }

    /// Declares a newly fetched instruction at `cycle`, attaching its `0x<pc>: <disasm>` label,
    /// and returns its `in_file_id` handle for subsequent stage/retire events.
    pub fn begin_instruction(
        &mut self,
        cycle: u64,
        sim_id: u64,
        thread_id: u32,
        pc: u64,
        disasm: &str,
    ) -> u64 {
        let id = self.next_in_file_id;
        self.next_in_file_id += 1;
        self.push_event(
            cycle,
            RawKanataBody::InsnStart {
                id,
                sim_id,
                thread_id,
            },
        );
        self.push_event(
            cycle,
            RawKanataBody::Label {
                id,
                label_type: 0,
                text: format!("0x{pc:08x}: {}", Self::sanitize_tab(disasm)),
            },
        );
        id
    }

    /// Transitions instruction `id` on `lane` into `stage` at `cycle` (automatically closing
    /// any previously open stage on `(id, lane)` with an `E` record).
    pub fn enter_stage(&mut self, cycle: u64, id: u64, lane: u32, stage: PipelineStage) {
        if let Some(prev) = self.active_stage.remove(&(id, lane)) {
            self.push_event(
                cycle,
                RawKanataBody::StageEnd {
                    id,
                    lane,
                    stage: prev,
                },
            );
        }
        let stage_name = Self::sanitize_tab(stage.as_str());
        self.active_stage.insert((id, lane), stage_name.clone());
        self.push_event(
            cycle,
            RawKanataBody::StageStart {
                id,
                lane,
                stage: stage_name,
            },
        );
    }

    /// Explicitly ends `stage` for instruction `id` on `lane` at `cycle` (`E` record).
    pub fn exit_stage(&mut self, cycle: u64, id: u64, lane: u32, stage: PipelineStage) {
        let name = Self::sanitize_tab(stage.as_str());
        if self.active_stage.get(&(id, lane)).map(String::as_str) == Some(name.as_str()) {
            self.active_stage.remove(&(id, lane));
        }
        self.push_event(
            cycle,
            RawKanataBody::StageEnd {
                id,
                lane,
                stage: name,
            },
        );
    }

    /// Attaches a stall annotation (`reason`) to instruction `id` at `cycle` (both Konata
    /// stage overlay `type=2` and mouseover detail `type=1`).
    pub fn annotate_stall(&mut self, cycle: u64, id: u64, reason: &str) {
        let clean = Self::sanitize_tab(reason);
        self.push_event(
            cycle,
            RawKanataBody::Label {
                id,
                label_type: 2,
                text: format!("STALL:{clean}"),
            },
        );
        self.push_event(
            cycle,
            RawKanataBody::Label {
                id,
                label_type: 1,
                text: format!(" [stall @{cycle}: {clean}]"),
            },
        );
    }

    /// Records a data-hazard wakeup / forwarding dependency arrow from `producer_id` to `consumer_id`.
    pub fn record_wakeup(&mut self, cycle: u64, consumer_id: u64, producer_id: u64) {
        self.push_event(
            cycle,
            RawKanataBody::Wakeup {
                consumer_id,
                producer_id,
                dep_type: 0,
            },
        );
    }

    /// Marks instruction `id` as architecturally retired (`R\t<id>\t<retire_id>\t0`) at `cycle`.
    pub fn retire_instruction(&mut self, cycle: u64, id: u64) {
        self.close_all_lanes(cycle, id);
        let retire_id = self.next_retire_id;
        self.next_retire_id += 1;
        self.push_event(
            cycle,
            RawKanataBody::Retire {
                id,
                retire_id,
                flushed: false,
            },
        );
    }

    /// Marks instruction `id` as squashed/flushed (`R\t<id>\t0\t1`) at `cycle` with a reason label.
    pub fn flush_instruction(&mut self, cycle: u64, id: u64, reason: &str) {
        self.close_all_lanes(cycle, id);
        let clean = Self::sanitize_tab(reason);
        self.push_event(
            cycle,
            RawKanataBody::Label {
                id,
                label_type: 1,
                text: format!(" [FLUSH @{cycle}: {clean}]"),
            },
        );
        self.push_event(
            cycle,
            RawKanataBody::Retire {
                id,
                retire_id: 0,
                flushed: true,
            },
        );
    }

    fn close_all_lanes(&mut self, cycle: u64, id: u64) {
        let lanes: Vec<(u32, String)> = self
            .active_stage
            .range((id, 0)..=(id, u32::MAX))
            .map(|(&(_, lane), stg)| (lane, stg.clone()))
            .collect();
        for (lane, stg) in lanes {
            self.active_stage.remove(&(id, lane));
            self.push_event(
                cycle,
                RawKanataBody::StageEnd {
                    id,
                    lane,
                    stage: stg,
                },
            );
        }
    }

    /// Records a complete 5-stage (or partially squashed) [`KanataInstructionLifecycle`],
    /// automatically scheduling chronologically sorted `I`, `L`, `S`, `E`, and `R` records.
    pub fn record_lifecycle(&mut self, item: &KanataInstructionLifecycle) -> u64 {
        let mut last_cyc = item.if_cycle;
        let id = self.begin_instruction(
            last_cyc,
            item.sim_id,
            item.thread_id,
            item.pc,
            &item.disasm,
        );
        self.enter_stage(last_cyc, id, 0, PipelineStage::If);

        let stages = [
            (item.id_cycle, PipelineStage::Id),
            (item.ex_cycle, PipelineStage::Ex),
            (item.mem_cycle, PipelineStage::Mem),
            (item.wb_cycle, PipelineStage::Wb),
        ];
        for (maybe_cyc, stg) in stages {
            if let Some(c) = maybe_cyc {
                last_cyc = last_cyc.max(c);
                self.enter_stage(last_cyc, id, 0, stg);
            }
        }

        if let Some(note) = &item.annotation {
            if !item.flushed {
                let stall_cyc = item.id_cycle.unwrap_or(item.if_cycle).max(item.if_cycle);
                self.annotate_stall(stall_cyc, id, note);
            }
        }

        let finish_cyc = item.end_cycle.max(last_cyc);
        if item.flushed {
            let reason = item
                .annotation
                .as_deref()
                .unwrap_or("branch misprediction");
            self.flush_instruction(finish_cyc, id, reason);
        } else {
            self.retire_instruction(finish_cyc, id);
        }
        id
    }

    /// Number of instructions registered in this exporter.
    pub fn instruction_count(&self) -> u64 {
        self.next_in_file_id
    }

    /// Serializes all recorded events into a chronologically sorted `Kanata\t0004` log string.
    pub fn export(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "{KANATA_HEADER_V0004}");

        if self.events.is_empty() {
            let _ = writeln!(out, "C=\t0");
            return out;
        }

        let mut sorted = self.events.clone();
        sorted.sort_by(|a, b| a.cycle.cmp(&b.cycle).then_with(|| a.seq.cmp(&b.seq)));

        let start_cycle = sorted[0].cycle;
        let _ = writeln!(out, "C=\t{start_cycle}");
        let mut current_cycle = start_cycle;

        for ev in &sorted {
            if ev.cycle > current_cycle {
                let delta = ev.cycle - current_cycle;
                let _ = writeln!(out, "C\t{delta}");
                current_cycle = ev.cycle;
            }
            match &ev.body {
                RawKanataBody::InsnStart {
                    id,
                    sim_id,
                    thread_id,
                } => {
                    let _ = writeln!(out, "I\t{id}\t{sim_id}\t{thread_id}");
                }
                RawKanataBody::Label {
                    id,
                    label_type,
                    text,
                } => {
                    let _ = writeln!(out, "L\t{id}\t{label_type}\t{text}");
                }
                RawKanataBody::StageStart { id, lane, stage } => {
                    let _ = writeln!(out, "S\t{id}\t{lane}\t{stage}");
                }
                RawKanataBody::StageEnd { id, lane, stage } => {
                    let _ = writeln!(out, "E\t{id}\t{lane}\t{stage}");
                }
                RawKanataBody::Wakeup {
                    consumer_id,
                    producer_id,
                    dep_type,
                } => {
                    let _ = writeln!(out, "W\t{consumer_id}\t{producer_id}\t{dep_type}");
                }
                RawKanataBody::Retire {
                    id,
                    retire_id,
                    flushed,
                } => {
                    let r_type = u8::from(*flushed);
                    let _ = writeln!(out, "R\t{id}\t{retire_id}\t{r_type}");
                }
            }
        }
        out
    }
}

/// Parsed summary of a single instruction reconstructed from a `Kanata\t0004` log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedKanataInsn {
    /// In-file instruction ID.
    pub id: u64,
    /// Simulator instruction ID.
    pub sim_id: u64,
    /// Thread ID.
    pub thread_id: u32,
    /// Cycle at which `I` was emitted.
    pub start_cycle: u64,
    /// Primary label (`type = 0`).
    pub primary_label: String,
    /// Sequence of `(stage_name, start_cycle, end_cycle)` intervals observed.
    pub stages: Vec<(String, u64, Option<u64>)>,
    /// Completion cycle (`R` record), if closed.
    pub retire_cycle: Option<u64>,
    /// `true` if `R` had `type == 1` (flushed/squashed).
    pub flushed: bool,
}

/// Validated representation of a parsed `Kanata\t0004` trace file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedKanataTrace {
    /// Initial cycle declared by `C=`.
    pub initial_cycle: u64,
    /// Final cycle reached at end of trace.
    pub final_cycle: u64,
    /// Reconstructed instructions keyed by `in_file_id`.
    pub instructions: BTreeMap<u64, ParsedKanataInsn>,
    /// Total wakeup dependency edges `(consumer, producer)`.
    pub wakeups: Vec<(u64, u64)>,
    /// Count of committed (`R ... 0`) instructions.
    pub retired_count: usize,
    /// Count of squashed/flushed (`R ... 1`) instructions.
    pub flushed_count: usize,
}

/// Syntax or semantic validation error encountered when parsing a `Kanata\t0004` trace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KanataParseError {
    /// Missing or malformed `Kanata\t0004` header on line 1.
    InvalidHeader(String),
    /// Malformed command or integer argument on `line_no` (1-indexed).
    MalformedRecord {
        /// 1-indexed line number.
        line_no: usize,
        /// Explanation of failure.
        detail: String,
    },
    /// Reference to an undeclared `in_file_id` before `I`.
    UnknownInstructionId {
        /// 1-indexed line number.
        line_no: usize,
        /// Undeclared ID.
        id: u64,
    },
}

/// Parses and validates a `Kanata\t0004` log string (verifying header, monotonic cycles,
/// instruction declarations, stage transitions, wakeups, and retire/flush statuses).
pub fn parse_kanata_v0004(log: &str) -> Result<ParsedKanataTrace, KanataParseError> {
    let mut lines = log.lines().enumerate();
    let Some((_, first_line)) = lines.next() else {
        return Err(KanataParseError::InvalidHeader(String::new()));
    };
    if first_line != KANATA_HEADER_V0004 {
        return Err(KanataParseError::InvalidHeader(String::from(first_line)));
    }

    let mut initial_cycle = 0u64;
    let mut current_cycle = 0u64;
    let mut saw_c_eq = false;
    let mut instructions: BTreeMap<u64, ParsedKanataInsn> = BTreeMap::new();
    let mut wakeups = Vec::new();
    let mut retired_count = 0usize;
    let mut flushed_count = 0usize;

    for (zero_idx, raw_line) in lines {
        let line_no = zero_idx + 1;
        if raw_line.trim().is_empty() || raw_line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = raw_line.split('\t').collect();
        let cmd = parts[0];

        match cmd {
            "C=" => {
                let c = parse_u64_field(&parts, 1, line_no)?;
                if !saw_c_eq {
                    initial_cycle = c;
                    saw_c_eq = true;
                }
                current_cycle = c;
            }
            "C" => {
                let delta = parse_i64_field(&parts, 1, line_no)?;
                if delta < 0 {
                    return Err(KanataParseError::MalformedRecord {
                        line_no,
                        detail: format!("negative cycle delta {delta} is illegal in Kanata 0004"),
                    });
                }
                current_cycle = current_cycle.saturating_add(delta as u64);
            }
            "I" => {
                let id = parse_u64_field(&parts, 1, line_no)?;
                let sim_id = parse_u64_field(&parts, 2, line_no)?;
                let tid_raw = parse_u64_field(&parts, 3, line_no)?;
                let tid = u32::try_from(tid_raw).map_err(|_| KanataParseError::MalformedRecord {
                    line_no,
                    detail: format!("thread id {tid_raw} exceeds u32::MAX in I record"),
                })?;
                instructions.insert(
                    id,
                    ParsedKanataInsn {
                        id,
                        sim_id,
                        thread_id: tid,
                        start_cycle: current_cycle,
                        primary_label: String::new(),
                        stages: Vec::new(),
                        retire_cycle: None,
                        flushed: false,
                    },
                );
            }
            "L" => {
                let id = parse_u64_field(&parts, 1, line_no)?;
                let ltype = parse_u64_field(&parts, 2, line_no)?;
                let text = parts.get(3).copied().unwrap_or("");
                let insn = instructions
                    .get_mut(&id)
                    .ok_or(KanataParseError::UnknownInstructionId { line_no, id })?;
                if ltype == 0 {
                    insn.primary_label.push_str(text);
                }
            }
            "S" => {
                let id = parse_u64_field(&parts, 1, line_no)?;
                let _lane = parse_u64_field(&parts, 2, line_no)?;
                let stg = parts.get(3).ok_or_else(|| KanataParseError::MalformedRecord {
                    line_no,
                    detail: String::from("missing stage name in S record"),
                })?;
                let insn = instructions
                    .get_mut(&id)
                    .ok_or(KanataParseError::UnknownInstructionId { line_no, id })?;
                insn.stages.push((String::from(*stg), current_cycle, None));
            }
            "E" => {
                let id = parse_u64_field(&parts, 1, line_no)?;
                let _lane = parse_u64_field(&parts, 2, line_no)?;
                let stg = parts.get(3).ok_or_else(|| KanataParseError::MalformedRecord {
                    line_no,
                    detail: String::from("missing stage name in E record"),
                })?;
                let insn = instructions
                    .get_mut(&id)
                    .ok_or(KanataParseError::UnknownInstructionId { line_no, id })?;
                if let Some(open) = insn
                    .stages
                    .iter_mut()
                    .rev()
                    .find(|(name, _, end)| name == stg && end.is_none())
                {
                    open.2 = Some(current_cycle);
                }
            }
            "W" => {
                let consumer = parse_u64_field(&parts, 1, line_no)?;
                let producer = parse_u64_field(&parts, 2, line_no)?;
                if !instructions.contains_key(&consumer) {
                    return Err(KanataParseError::UnknownInstructionId {
                        line_no,
                        id: consumer,
                    });
                }
                if !instructions.contains_key(&producer) {
                    return Err(KanataParseError::UnknownInstructionId {
                        line_no,
                        id: producer,
                    });
                }
                wakeups.push((consumer, producer));
            }
            "R" => {
                let id = parse_u64_field(&parts, 1, line_no)?;
                let _ret_id = parse_u64_field(&parts, 2, line_no)?;
                let rtype = parse_u64_field(&parts, 3, line_no)?;
                let insn = instructions
                    .get_mut(&id)
                    .ok_or(KanataParseError::UnknownInstructionId { line_no, id })?;
                insn.retire_cycle = Some(current_cycle);
                insn.flushed = rtype != 0;
                if insn.flushed {
                    flushed_count += 1;
                } else {
                    retired_count += 1;
                }
            }
            other => {
                return Err(KanataParseError::MalformedRecord {
                    line_no,
                    detail: format!("unrecognized Kanata command `{other}`"),
                });
            }
        }
    }

    Ok(ParsedKanataTrace {
        initial_cycle,
        final_cycle: current_cycle,
        instructions,
        wakeups,
        retired_count,
        flushed_count,
    })
}

fn parse_u64_field(parts: &[&str], idx: usize, line_no: usize) -> Result<u64, KanataParseError> {
    let raw = parts.get(idx).ok_or_else(|| KanataParseError::MalformedRecord {
        line_no,
        detail: format!("missing field #{idx}"),
    })?;
    raw.parse::<u64>().map_err(|_| KanataParseError::MalformedRecord {
        line_no,
        detail: format!("invalid u64 `{raw}`"),
    })
}

fn parse_i64_field(parts: &[&str], idx: usize, line_no: usize) -> Result<i64, KanataParseError> {
    let raw = parts.get(idx).ok_or_else(|| KanataParseError::MalformedRecord {
        line_no,
        detail: format!("missing field #{idx}"),
    })?;
    raw.parse::<i64>().map_err(|_| KanataParseError::MalformedRecord {
        line_no,
        detail: format!("invalid i64 `{raw}`"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kanata_v0004_exports_overlapping_pipeline_stalls_wakeups_and_flushes_cleanly() {
        let mut exp = KanataExporter::new();

        // Instruction 0: `ld a0, 0(sp)` retiring normally across cycles 10..15
        let i0 = exp.record_lifecycle(&KanataInstructionLifecycle {
            sim_id: 100,
            thread_id: 0,
            pc: 0x8000_0000,
            disasm: String::from("ld a0, 0(sp)"),
            if_cycle: 10,
            id_cycle: Some(11),
            ex_cycle: Some(12),
            mem_cycle: Some(13),
            wb_cycle: Some(14),
            end_cycle: 15,
            flushed: false,
            annotation: None,
        });

        // Instruction 1: `bne a0, zero, target` experiencing a 1-cycle load-use stall in ID!
        let i1 = exp.record_lifecycle(&KanataInstructionLifecycle {
            sim_id: 101,
            thread_id: 0,
            pc: 0x8000_0004,
            disasm: String::from("bne a0, zero, 0x80000040"),
            if_cycle: 11,
            id_cycle: Some(12),
            ex_cycle: Some(14), // Stalled 1 extra cycle in ID waiting for `ld` MEM forwarding!
            mem_cycle: Some(15),
            wb_cycle: Some(16),
            end_cycle: 17,
            flushed: false,
            annotation: Some(String::from("Load-Use hazard on a0")),
        });
        exp.record_wakeup(14, i1, i0);

        // Instruction 2: wrong-path `addi t0, t0, 1` fetched at cycle 12 and flushed at cycle 14!
        let _i2 = exp.record_lifecycle(&KanataInstructionLifecycle {
            sim_id: 102,
            thread_id: 0,
            pc: 0x8000_0008,
            disasm: String::from("addi t0, t0, 1"),
            if_cycle: 12,
            id_cycle: Some(13),
            ex_cycle: None,
            mem_cycle: None,
            wb_cycle: None,
            end_cycle: 14,
            flushed: true,
            annotation: Some(String::from("Branch misprediction redirect")),
        });

        let log = exp.export();
        assert!(log.starts_with("Kanata\t0004\nC=\t10\n"));
        assert!(log.contains("\nI\t0\t100\t0\n"));
        assert!(log.contains("\nS\t0\t0\tIF\n"));
        assert!(log.contains("\nE\t0\t0\tIF\n"));
        assert!(log.contains("\nW\t1\t0\t0\n"));
        assert!(log.contains("\nR\t2\t0\t1\n")); // Flushed wrong-path insn!
        assert!(log.contains("\nR\t0\t0\t0\n")); // Retired load!

        let parsed = parse_kanata_v0004(&log).expect("generated Kanata v0004 must parse cleanly");
        assert_eq!(parsed.initial_cycle, 10);
        assert_eq!(parsed.final_cycle, 17);
        assert_eq!(parsed.instructions.len(), 3);
        assert_eq!(parsed.retired_count, 2);
        assert_eq!(parsed.flushed_count, 1);
        assert_eq!(parsed.wakeups, vec![(1, 0)]);
        assert_eq!(parsed.instructions[&0].stages.len(), 5);
        assert!(parsed.instructions[&2].flushed);
    }

    #[test]
    fn kanata_parser_rejects_bad_header_negative_cycles_and_unknown_ids() {
        assert!(matches!(
            parse_kanata_v0004("Kanata\t0003\nC=\t0\n"),
            Err(KanataParseError::InvalidHeader(_))
        ));
        assert!(matches!(
            parse_kanata_v0004("Kanata\t0004\nC=\t5\nC\t-1\n"),
            Err(KanataParseError::MalformedRecord { .. })
        ));
        assert!(matches!(
            parse_kanata_v0004("Kanata\t0004\nC=\t0\nS\t99\t0\tIF\n"),
            Err(KanataParseError::UnknownInstructionId { id: 99, .. })
        ));
    }

    #[test]
    fn kanata_supports_dual_issue_lanes_custom_stages_and_explicit_exit() {
        let mut exp = KanataExporter::new();
        let a = exp.begin_instruction(0, 1, 0, 0x8000_0000, "add x1, x2, x3");
        let b = exp.begin_instruction(0, 2, 0, 0x8000_0004, "sub x4, x5, x6");

        exp.enter_stage(0, a, 0, PipelineStage::If);
        exp.enter_stage(0, b, 1, PipelineStage::If);
        exp.enter_stage(1, a, 0, PipelineStage::Custom(String::from("RN")));
        exp.exit_stage(2, a, 0, PipelineStage::Custom(String::from("RN")));
        exp.enter_stage(2, a, 0, PipelineStage::Ex);
        exp.enter_stage(1, b, 1, PipelineStage::Ex);
        exp.retire_instruction(3, a);
        exp.retire_instruction(3, b);

        let text = exp.export();
        let parsed = parse_kanata_v0004(&text).unwrap();
        assert_eq!(parsed.retired_count, 2);
        assert_eq!(parsed.final_cycle, 3);
    }

    #[test]
    fn kanata_empty_export_and_tab_sanitization_roundtrip_cleanly() {
        let empty = KanataExporter::new().export();
        let parsed_empty = parse_kanata_v0004(&empty).unwrap();
        assert_eq!(parsed_empty.instructions.len(), 0);

        let mut exp = KanataExporter::new();
        let id = exp.begin_instruction(5, 0, 0, 0x8000_1000, "addi\ta0,\ta0,\t1\n");
        exp.enter_stage(5, id, 0, PipelineStage::If);
        exp.annotate_stall(6, id, "I-Cache\tmiss\nwait");
        exp.retire_instruction(8, id);

        let log = exp.export();
        let parsed = parse_kanata_v0004(&log).unwrap();
        assert_eq!(parsed.retired_count, 1);
        assert!(!parsed.instructions[&id].primary_label.contains('\t'));

        // Custom stage containing tabs/newlines must also be sanitized cleanly!
        let mut exp_custom = KanataExporter::new();
        let cid = exp_custom.begin_instruction(0, 7, 0, 0x8000_2000, "ld a0, 0(a1)");
        let dirty_stage = PipelineStage::Custom(String::from("LSQ\twait\n1"));
        exp_custom.enter_stage(0, cid, 0, dirty_stage.clone());
        exp_custom.exit_stage(2, cid, 0, dirty_stage);
        exp_custom.retire_instruction(3, cid);
        let parsed_custom = parse_kanata_v0004(&exp_custom.export()).unwrap();
        assert_eq!(parsed_custom.instructions[&cid].stages[0].0, "LSQ wait 1");
        assert_eq!(parsed_custom.instructions[&cid].stages[0].2, Some(2));
    }

    #[test]
    fn kanata_parser_rejects_thread_id_overflowing_u32() {
        let log = "Kanata\t0004\nC=\t0\nI\t0\t1\t4294967296\n";
        let err = parse_kanata_v0004(log).expect_err("thread id exceeding u32::MAX must error");
        assert!(matches!(
            err,
            KanataParseError::MalformedRecord { line_no: 3, .. }
        ));
    }
}
