//! # 硬件故障注入与操作系统可靠性压力测试引擎
//! # (Hardware Fault Injection & OS Reliability Stress Engine)
//!
//! 本模块用于在确定性指令退休点（`instret`）向 RISC-V 全系统模拟器注入可控硬件故障，
//! 以验证教学微内核与 OpenEuler 内核驱动在极端异常下的容错恢复能力：
//! - DRAM 单粒子翻转（SEU Bit-Flip）；
//! - PLIC 虚假外部中断风暴（Spurious IRQ）；
//! - VirtIO-Block 磁盘扇区静默数据损坏（Silent Data Corruption）；
//! - 强制全核/本地 TLB 冲刷（Stress Sv39 Page-Table Walker）；
//! - 系统总线随机或周期性拥塞延迟（Bus Cycle Stalls）。

use crate::profiler::json_escape;
use std::fmt;

/// 标准 VirtIO 块设备扇区字节大小（512 Bytes）。
/// Standard 512-byte VirtIO block sector size.
pub const VIRTIO_SECTOR_BYTES: usize = 512;

/// 可注入的底层硬件故障动作枚举。
/// Hardware-level fault injection primitive actions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FaultAction {
    /// 对物理地址 `paddr` 处的 64 位字（或可用字节范围）按 `xor_mask` 翻转比特（模拟宇宙射线单粒子翻转 SEU）。
    /// Flips bit(s) in physical DRAM at `paddr` using `xor_mask`.
    FlipDramBit {
        /// 目标物理地址 / Target physical address in DRAM.
        paddr: u64,
        /// 64 位异或翻转掩码 / 64-bit XOR bitmask applied in little-endian order.
        xor_mask: u64,
    },
    /// 向 PLIC 注入指定编号的虚假外部中断（测试中断处理程序幂等性与防抖能力）。
    /// Injects a spurious external interrupt line `irq` into the PLIC.
    InjectSpuriousIrq {
        /// 外部中断源编号 / PLIC interrupt source ID.
        irq: u32,
    },
    /// 对 VirtIO 块设备的指定扇区进行字节异或破坏（测试文件系统校验和与块驱动重试逻辑）。
    /// Corrupts bytes within a 512-byte VirtIO block sector using `xor_byte`.
    CorruptVirtioSector {
        /// 512B 扇区索引 / 512-byte sector index.
        sector: u64,
        /// 扇区首字节/校验字节异或掩码 / XOR byte mask applied to corrupt sector payload.
        xor_byte: u8,
    },
    /// 强制冲刷处理器 TLB（高频触发 Sv39 硬件页表遍历，检验页表一致性与 `sfence.vma` 正确性）。
    /// Forces an immediate TLB flush across active address spaces.
    ForceTlbFlush,
    /// 在当前访存或取指总线上注入额外停顿周期（模拟多核总线争用与慢速外设响应）。
    /// Injects extra memory/system bus stall cycles.
    StallBusCycles {
        /// 额外停顿时钟周期数 / Additional stall cycles injected.
        extra_cycles: u16,
    },
}

impl FaultAction {
    /// 生成可读的硬件故障动作描述字符串（用于审计日志与 Markdown/JSON 报告）。
    /// Formats a concise human-readable description of this fault action.
    pub fn describe(&self) -> String {
        match self {
            FaultAction::FlipDramBit { paddr, xor_mask } => {
                format!("FlipDramBit(paddr=0x{:x}, xor_mask=0x{:x})", paddr, xor_mask)
            }
            FaultAction::InjectSpuriousIrq { irq } => {
                format!("InjectSpuriousIrq(irq={})", irq)
            }
            FaultAction::CorruptVirtioSector { sector, xor_byte } => {
                format!(
                    "CorruptVirtioSector(sector={}, xor_byte=0x{:02x})",
                    sector, xor_byte
                )
            }
            FaultAction::ForceTlbFlush => "ForceTlbFlush".to_string(),
            FaultAction::StallBusCycles { extra_cycles } => {
                format!("StallBusCycles(extra_cycles={})", extra_cycles)
            }
        }
    }

    /// 返回故障动作类别短名 / Returns the variant category tag.
    pub fn kind_name(&self) -> &'static str {
        match self {
            FaultAction::FlipDramBit { .. } => "FlipDramBit",
            FaultAction::InjectSpuriousIrq { .. } => "InjectSpuriousIrq",
            FaultAction::CorruptVirtioSector { .. } => "CorruptVirtioSector",
            FaultAction::ForceTlbFlush => "ForceTlbFlush",
            FaultAction::StallBusCycles { .. } => "StallBusCycles",
        }
    }
}

impl fmt::Display for FaultAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.describe())
    }
}

/// 故障注入调度规则，支持单次触发（One-Shot）与周期性触发（Periodic）。
/// Scheduled fault injection rule supporting one-shot and bounded periodic firing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaultRule {
    /// 规则唯一编号 / Unique rule identifier.
    pub id: u32,
    /// 规则人类可读名称 / Descriptive rule name.
    pub name: String,
    /// 首次触发的目标退休指令数 / First trigger threshold in retired instructions.
    pub trigger_instret: u64,
    /// 周期性重复间隔（`None` 表示仅单次触发，`Some(period)` 表示每隔 `period` 条指令重复触发）。
    /// Optional repeat interval in retired instructions (`None` for one-shot).
    pub repeat_every: Option<u64>,
    /// 最大触发次数上限（若为 `0` 则永不触发） / Maximum allowed firings for this rule.
    pub max_fires: u32,
    /// 触发时执行的故障动作 / Fault action emitted when triggered.
    pub action: FaultAction,
}

/// 故障实际触发审计条目。
/// Audit log record emitted each time a `FaultRule` fires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaultAuditEntry {
    /// 触发规则的 ID / Fired rule ID.
    pub rule_id: u32,
    /// 触发规则的名称 / Fired rule name.
    pub name: String,
    /// 实际触发时的 `instret` / Retired instruction count at firing time.
    pub fired_at_instret: u64,
    /// 故障动作详细描述 / Human-readable description of the injected fault.
    pub action_desc: String,
}

/// 内核或驱动程序在故障注入后的自愈/容错观测记录。
/// Recorded OS kernel or device driver resilience/recovery observation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaultRecoveryNote {
    /// 观测到恢复行为时的 `instret` / Retired instruction timestamp of recovery.
    pub instret: u64,
    /// 关联的故障规则 ID（可选） / Optional associated fault rule ID.
    pub rule_id: Option<u32>,
    /// 恢复结果说明 / Description of kernel recovery behavior.
    pub detail: String,
}

#[derive(Debug, Clone)]
struct RuleRuntimeState {
    rule: FaultRule,
    fires_count: u32,
    next_trigger: u64,
    exhausted: bool,
}

impl RuleRuntimeState {
    fn new(rule: FaultRule) -> Self {
        let exhausted = rule.max_fires == 0;
        let next_trigger = rule.trigger_instret;
        Self {
            rule,
            fires_count: 0,
            next_trigger,
            exhausted,
        }
    }

    fn reset(&mut self) {
        self.fires_count = 0;
        self.next_trigger = self.rule.trigger_instret;
        self.exhausted = self.rule.max_fires == 0;
    }
}

/// 确定性硬件故障注入调度器与韧性评估报告生成器。
/// Deterministic hardware fault injector, audit recorder, and resilience report generator.
#[derive(Debug, Clone)]
pub struct FaultInjector {
    enabled: bool,
    next_rule_id: u32,
    states: Vec<RuleRuntimeState>,
    audit_log: Vec<FaultAuditEntry>,
    recovery_notes: Vec<FaultRecoveryNote>,
    last_polled_instret: u64,
}

impl FaultInjector {
    /// 创建默认启用的空故障注入器 / Creates an enabled, empty `FaultInjector`.
    pub fn new() -> Self {
        Self {
            enabled: true,
            next_rule_id: 1,
            states: Vec::new(),
            audit_log: Vec::new(),
            recovery_notes: Vec::new(),
            last_polled_instret: 0,
        }
    }

    /// 从一组预定义规则构建故障注入器 / Creates a `FaultInjector` pre-populated with `rules`.
    pub fn with_rules(rules: Vec<FaultRule>) -> Self {
        let mut injector = Self::new();
        for rule in rules {
            injector.add_rule(rule);
        }
        injector
    }

    /// 启用或全局挂起故障注入器 / Enables or suspends fault firing during `poll`.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// 查询故障注入器当前是否启用 / Returns `true` if fault injection is currently active.
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// 注册一条自定义 `FaultRule`，返回其规则 ID。
    /// Registers a `FaultRule` and returns its `id`.
    pub fn add_rule(&mut self, rule: FaultRule) -> u32 {
        let id = rule.id;
        if id >= self.next_rule_id {
            self.next_rule_id = id.saturating_add(1);
        }
        self.states.push(RuleRuntimeState::new(rule));
        id
    }

    /// 便捷添加单次触发（One-Shot）故障规则，返回自动分配的规则 ID。
    /// Convenience method to schedule a one-shot fault rule (`repeat_every = None, max_fires = 1`).
    pub fn add_one_shot(
        &mut self,
        name: impl Into<String>,
        trigger_instret: u64,
        action: FaultAction,
    ) -> u32 {
        let id = self.next_rule_id;
        self.next_rule_id = self.next_rule_id.saturating_add(1);
        self.add_rule(FaultRule {
            id,
            name: name.into(),
            trigger_instret,
            repeat_every: None,
            max_fires: 1,
            action,
        })
    }

    /// 便捷添加周期性触发（Periodic）故障规则，返回自动分配的规则 ID。
    /// Convenience method to schedule a periodic fault rule.
    pub fn add_periodic(
        &mut self,
        name: impl Into<String>,
        trigger_instret: u64,
        repeat_every: u64,
        max_fires: u32,
        action: FaultAction,
    ) -> u32 {
        let id = self.next_rule_id;
        self.next_rule_id = self.next_rule_id.saturating_add(1);
        self.add_rule(FaultRule {
            id,
            name: name.into(),
            trigger_instret,
            repeat_every: Some(repeat_every),
            max_fires,
            action,
        })
    }

    /// 按 `rule_id` 移除规则，若存在则返回 `true`。
    /// Removes a scheduled rule by `rule_id`.
    pub fn remove_rule(&mut self, rule_id: u32) -> bool {
        let before = self.states.len();
        self.states.retain(|s| s.rule.id != rule_id);
        self.states.len() != before
    }

    /// 重置所有规则的触发计数、清空审计日志与恢复记录（保留规则定义本身）。
    /// Resets firing counters and clears audit/recovery logs while preserving configured rules.
    pub fn reset(&mut self) {
        for state in &mut self.states {
            state.reset();
        }
        self.audit_log.clear();
        self.recovery_notes.clear();
        self.last_polled_instret = 0;
    }

    /// 在当前退休指令数 `current_instret` 轮询所有规则，返回本拍应立即执行的 `FaultAction` 列表并写入审计日志。
    ///
    /// - 单次规则（`repeat_every: None`）在首次满足 `current_instret >= trigger_instret` 时触发且仅触发一次；
    /// - 周期规则（`repeat_every: Some(period)`）按无漂移基准步进 `next_trigger`，且单次 `poll` 对同一规则最多触发一次（避免同拍偶数次异或抵消位翻转），直至达到 `max_fires`。
    pub fn poll(&mut self, current_instret: u64) -> Vec<FaultAction> {
        self.last_polled_instret = current_instret;
        if !self.enabled {
            return Vec::new();
        }

        let mut fired_actions = Vec::new();
        for state in &mut self.states {
            if state.exhausted || state.fires_count >= state.rule.max_fires {
                state.exhausted = true;
                continue;
            }
            if current_instret < state.next_trigger {
                continue;
            }

            let action = state.rule.action.clone();
            let action_desc = action.describe();
            self.audit_log.push(FaultAuditEntry {
                rule_id: state.rule.id,
                name: state.rule.name.clone(),
                fired_at_instret: current_instret,
                action_desc,
            });
            fired_actions.push(action);
            state.fires_count += 1;

            if state.fires_count >= state.rule.max_fires {
                state.exhausted = true;
            } else {
                match state.rule.repeat_every {
                    None => {
                        state.exhausted = true;
                    }
                    Some(0) => {
                        state.next_trigger = current_instret.saturating_add(1);
                    }
                    Some(period) => {
                        // Advance along exact non-drifting schedule past `current_instret`
                        while state.next_trigger <= current_instret {
                            match state.next_trigger.checked_add(period) {
                                Some(next) => state.next_trigger = next,
                                None => {
                                    state.exhausted = true;
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }
        fired_actions
    }

    /// 记录一条内核/驱动故障恢复事件说明（将展示在韧性评估报告中）。
    /// Records an OS kernel/driver recovery observation for resilience reporting.
    pub fn record_recovery(
        &mut self,
        instret: u64,
        rule_id: Option<u32>,
        detail: impl Into<String>,
    ) {
        self.recovery_notes.push(FaultRecoveryNote {
            instret,
            rule_id,
            detail: detail.into(),
        });
    }

    /// 获取完整故障触发审计日志切片 / Returns all recorded `FaultAuditEntry` items.
    pub fn audit_log(&self) -> &[FaultAuditEntry] {
        &self.audit_log
    }

    /// 获取恢复观测记录列表 / Returns all recorded OS recovery observations.
    pub fn recovery_notes(&self) -> &[FaultRecoveryNote] {
        &self.recovery_notes
    }

    /// 获取累计触发总次数 / Returns total number of faults injected so far.
    pub fn total_fires(&self) -> usize {
        self.audit_log.len()
    }

    /// 获取已注册规则数量 / Returns the number of configured fault rules.
    pub fn rule_count(&self) -> usize {
        self.states.len()
    }

    /// 查询某条规则当前的累计触发次数 / Returns how many times `rule_id` has fired.
    pub fn fires_for_rule(&self, rule_id: u32) -> Option<u32> {
        self.states
            .iter()
            .find(|s| s.rule.id == rule_id)
            .map(|s| s.fires_count)
    }

    /// 获取所有已配置规则的快照副本 / Returns a snapshot vector of all configured `FaultRule`s.
    pub fn rules(&self) -> Vec<FaultRule> {
        self.states.iter().map(|s| s.rule.clone()).collect()
    }

    /// 导出结构化 GitHub-Flavored Markdown 故障韧性评估报告（含规则汇总表、审计时间线与恢复记录）。
    /// Exports a formatted Markdown OS Fault Resilience Report.
    pub fn export_markdown_report(&self) -> String {
        let mut md = String::with_capacity(2048);
        md.push_str("# SimCore Hardware Fault Injection & OS Resilience Report\n\n");
        md.push_str(&format!(
            "- **Injector Status**: {}\n- **Configured Rules**: {}\n- **Total Faults Fired**: {}\n- **Recorded Recovery Events**: {}\n- **Last Polled Instret**: {}\n\n",
            if self.enabled { "Enabled" } else { "Suspended" },
            self.states.len(),
            self.audit_log.len(),
            self.recovery_notes.len(),
            self.last_polled_instret
        ));

        md.push_str("## 1. Fault Rule Schedule Summary\n\n");
        md.push_str("| Rule ID | Name | First Trigger | Repeat Period | Fired / Max | Action |\n");
        md.push_str("| :--- | :--- | ---: | ---: | ---: | :--- |\n");
        for s in &self.states {
            let period_str = match s.rule.repeat_every {
                Some(p) => format!("every {} insts", p),
                None => "one-shot".to_string(),
            };
            md.push_str(&format!(
                "| {} | `{}` | {} | {} | {} / {} | `{}` |\n",
                s.rule.id,
                s.rule.name.replace('|', "\\|"),
                s.rule.trigger_instret,
                period_str,
                s.fires_count,
                s.rule.max_fires,
                s.rule.action.describe()
            ));
        }

        md.push_str("\n## 2. Fault Injection Audit Timeline\n\n");
        if self.audit_log.is_empty() {
            md.push_str("_No hardware faults were triggered during this session._\n");
        } else {
            md.push_str("| # | Fired At (`instret`) | Rule ID | Rule Name | Injected Action |\n");
            md.push_str("| ---: | ---: | ---: | :--- | :--- |\n");
            for (idx, entry) in self.audit_log.iter().enumerate() {
                md.push_str(&format!(
                    "| {} | {} | {} | `{}` | `{}` |\n",
                    idx + 1,
                    entry.fired_at_instret,
                    entry.rule_id,
                    entry.name.replace('|', "\\|"),
                    entry.action_desc
                ));
            }
        }

        if !self.recovery_notes.is_empty() {
            md.push_str("\n## 3. OS Kernel Resilience & Recovery Observations\n\n");
            md.push_str("| Instret | Associated Rule | Recovery Observation |\n");
            md.push_str("| ---: | :--- | :--- |\n");
            for note in &self.recovery_notes {
                let rule_str = note
                    .rule_id
                    .map(|id| format!("#{}", id))
                    .unwrap_or_else(|| "-".to_string());
                md.push_str(&format!(
                    "| {} | {} | {} |\n",
                    note.instret,
                    rule_str,
                    note.detail.replace('|', "\\|")
                ));
            }
        }

        md
    }

    /// 导出严格符合 RFC 8259 的 JSON 故障审计与韧性评估报告。
    /// Exports a valid JSON Fault Injection & Resilience Report.
    pub fn export_json_report(&self) -> String {
        let mut json = String::with_capacity(2048);
        json.push_str("{");
        json.push_str(&format!(
            "\"enabled\":{},\"lastPolledInstret\":{},\"configuredRules\":{},\"totalFires\":{},",
            self.enabled,
            self.last_polled_instret,
            self.states.len(),
            self.audit_log.len()
        ));

        // Rules array
        json.push_str("\"rules\":[");
        for (idx, s) in self.states.iter().enumerate() {
            if idx > 0 {
                json.push(',');
            }
            let repeat_str = match s.rule.repeat_every {
                Some(p) => p.to_string(),
                None => "null".to_string(),
            };
            json.push_str(&format!(
                "{{\"id\":{},\"name\":\"{}\",\"triggerInstret\":{},\"repeatEvery\":{},\"maxFires\":{},\"firesCount\":{},\"exhausted\":{},\"actionKind\":\"{}\",\"actionDesc\":\"{}\"}}",
                s.rule.id,
                json_escape(&s.rule.name),
                s.rule.trigger_instret,
                repeat_str,
                s.rule.max_fires,
                s.fires_count,
                s.exhausted,
                s.rule.action.kind_name(),
                json_escape(&s.rule.action.describe())
            ));
        }
        json.push_str("],");

        // Audit log array
        json.push_str("\"auditLog\":[");
        for (idx, entry) in self.audit_log.iter().enumerate() {
            if idx > 0 {
                json.push(',');
            }
            json.push_str(&format!(
                "{{\"ruleId\":{},\"name\":\"{}\",\"firedAtInstret\":{},\"actionDesc\":\"{}\"}}",
                entry.rule_id,
                json_escape(&entry.name),
                entry.fired_at_instret,
                json_escape(&entry.action_desc)
            ));
        }
        json.push_str("],");

        // Recovery notes array
        json.push_str("\"recoveries\":[");
        for (idx, note) in self.recovery_notes.iter().enumerate() {
            if idx > 0 {
                json.push(',');
            }
            let rule_id_json = match note.rule_id {
                Some(id) => id.to_string(),
                None => "null".to_string(),
            };
            json.push_str(&format!(
                "{{\"instret\":{},\"ruleId\":{},\"detail\":\"{}\"}}",
                note.instret,
                rule_id_json,
                json_escape(&note.detail)
            ));
        }
        json.push_str("]}");
        json
    }
}

impl Default for FaultInjector {
    fn default() -> Self {
        Self::new()
    }
}

/// 辅助函数：将 `FlipDramBit` 故障动作安全施加到物理内存切片 `dram` 上（小端序按字节异或）。
/// Applies a `FlipDramBit` XOR mask onto `dram` starting at `paddr - dram_base`.
/// Returns `true` if `paddr` falls within `dram` bounds and at least one byte was modified.
pub fn apply_dram_bit_flip(dram: &mut [u8], dram_base: u64, paddr: u64, xor_mask: u64) -> bool {
    let Some(rel) = paddr.checked_sub(dram_base) else {
        return false;
    };
    let offset = rel as usize;
    if offset >= dram.len() {
        return false;
    }
    let mask_bytes = xor_mask.to_le_bytes();
    let avail = (dram.len() - offset).min(8);
    let mut changed = false;
    for i in 0..avail {
        if mask_bytes[i] != 0 {
            dram[offset + i] ^= mask_bytes[i];
            changed = true;
        }
    }
    changed
}

/// 辅助函数：将 `CorruptVirtioSector` 故障动作施加到块设备镜像切片 `disk` 的指定 512B 扇区。
/// Corrupts every 64th byte (starting at byte 0) of `sector` in `disk` with `xor_byte`, returning bytes touched.
pub fn apply_virtio_sector_corruption(disk: &mut [u8], sector: u64, xor_byte: u8) -> usize {
    let Some(start) = (sector as usize).checked_mul(VIRTIO_SECTOR_BYTES) else {
        return 0;
    };
    if start >= disk.len() || xor_byte == 0 {
        return 0;
    }
    let end = (start + VIRTIO_SECTOR_BYTES).min(disk.len());
    let mut touched = 0;
    let mut pos = start;
    while pos < end {
        disk[pos] ^= xor_byte;
        touched += 1;
        pos += 64;
    }
    touched
}
