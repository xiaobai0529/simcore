//! Google Goldfish Real-Time Clock (`rtc.rs`).
//!
//! Mapped at [`RTC_BASE`](crate::RTC_BASE) (`0x0010_1000`, size `0x1000`) with PLIC IRQ
//! [`RTC_IRQ`](crate::RTC_IRQ) (`11`), matching the standard QEMU `virt` real-time clock
//! (`compatible = "google,goldfish-rtc"`).
//!
//! Nanosecond wall-clock time is derived deterministically from `epoch_ns + clint.mtime() * 100`
//! (corresponding to the 10 MHz `timebase-frequency`, i.e., `100 ns` per tick) so executions
//! remain 100% reproducible under lockstep differential testing (`DiffTest`) and time-travel replay.

/// Offset of `TIME_LOW` (`+0x00`, R/W): low 32 bits of 64-bit ns clock; reading latches `TIME_HIGH`.
pub const RTC_TIME_LOW: u64 = 0x00;
/// Offset of `TIME_HIGH` (`+0x04`, R/W): high 32 bits latched by previous `TIME_LOW` read.
pub const RTC_TIME_HIGH: u64 = 0x04;
/// Offset of `ALARM_LOW` (`+0x08`, R/W): low 32 bits of 64-bit ns alarm; writing arms the alarm.
pub const RTC_ALARM_LOW: u64 = 0x08;
/// Offset of `ALARM_HIGH` (`+0x0c`, R/W): high 32 bits of 64-bit ns alarm (written before `ALARM_LOW`).
pub const RTC_ALARM_HIGH: u64 = 0x0c;
/// Offset of `IRQ_ENABLED` (`+0x10`, R/W): bit 0 enables driving the external interrupt line.
pub const RTC_IRQ_ENABLED: u64 = 0x10;
/// Offset of `CLEAR_ALARM` (`+0x14`, W): writing any value disarms an active alarm.
pub const RTC_CLEAR_ALARM: u64 = 0x14;
/// Offset of `ALARM_STATUS` (`+0x18`, R): returns `1` while an alarm is armed/running, `0` otherwise.
pub const RTC_ALARM_STATUS: u64 = 0x18;
/// Offset of `CLEAR_INTERRUPT` (`+0x1c`, W): writing any value clears a pending alarm interrupt.
pub const RTC_CLEAR_INTERRUPT: u64 = 0x1c;

/// Conversion factor from 10 MHz `CLINT.mtime` ticks to nanoseconds (`100 ns/tick`).
pub const NS_PER_MTIME_TICK: u64 = 100;

/// QEMU `virt` compatible Google Goldfish Real-Time Clock peripheral.
#[derive(Debug, Clone)]
pub struct GoldfishRtc {
    epoch_ns: u64,
    initial_epoch_ns: u64,
    time_high_latch: u32,
    has_latched_high: bool,
    time_high_write: u32,
    alarm_ns: u64,
    alarm_high_staging: u32,
    alarm_running: bool,
    irq_enabled: bool,
    irq_pending: bool,
}

impl Default for GoldfishRtc {
    fn default() -> Self {
        Self::new()
    }
}

impl GoldfishRtc {
    /// Creates a deterministic `GoldfishRtc` with `epoch_ns = 0`.
    pub fn new() -> Self {
        Self::with_epoch_ns(0)
    }

    /// Creates a deterministic `GoldfishRtc` anchored at `epoch_ns` nanoseconds at `mtime == 0`.
    pub fn with_epoch_ns(epoch_ns: u64) -> Self {
        Self {
            epoch_ns,
            initial_epoch_ns: epoch_ns,
            time_high_latch: (epoch_ns >> 32) as u32,
            has_latched_high: false,
            time_high_write: 0,
            alarm_ns: 0,
            alarm_high_staging: 0,
            alarm_running: false,
            irq_enabled: false,
            irq_pending: false,
        }
    }

    /// Resets transient registers, alarms, and pending interrupts while preserving `initial_epoch_ns`.
    pub fn reset(&mut self) {
        *self = Self::with_epoch_ns(self.initial_epoch_ns);
    }

    /// Returns the configured base epoch in nanoseconds (corresponding to `mtime == 0`).
    #[inline]
    pub fn epoch_ns(&self) -> u64 {
        self.epoch_ns
    }

    /// Configures both the active and reset-default base epoch in nanoseconds.
    pub fn set_epoch_ns(&mut self, epoch_ns: u64) {
        self.epoch_ns = epoch_ns;
        self.initial_epoch_ns = epoch_ns;
        self.time_high_latch = (epoch_ns >> 32) as u32;
        self.has_latched_high = false;
    }

    /// Computes the deterministic 64-bit nanosecond timestamp at `mtime`.
    #[inline]
    pub fn now_ns(&self, mtime: u64) -> u64 {
        self.epoch_ns
            .wrapping_add(mtime.wrapping_mul(NS_PER_MTIME_TICK))
    }

    /// Returns the currently programmed 64-bit alarm timestamp in nanoseconds.
    #[inline]
    pub fn alarm_ns(&self) -> u64 {
        self.alarm_ns
    }

    /// Returns `true` if an alarm is currently armed (`ALARM_STATUS == 1`).
    #[inline]
    pub fn alarm_running(&self) -> bool {
        self.alarm_running
    }

    /// Returns `true` if the alarm interrupt line (`RTC_IRQ = 11`) is asserted.
    #[inline]
    pub fn has_interrupt(&self) -> bool {
        self.irq_pending && self.irq_enabled
    }

    /// Evaluates whether an armed alarm has expired at `mtime`, latching `irq_pending` if reached.
    #[inline]
    pub fn poll_alarm(&mut self, mtime: u64) {
        if self.alarm_running && self.now_ns(mtime) >= self.alarm_ns {
            self.alarm_running = false;
            self.irq_pending = true;
        }
    }

    /// Side-effect-free 32-bit register inspection at `offset` (`0x00..0x20`).
    pub fn peek_u32(&self, offset: u64, mtime: u64) -> u32 {
        match offset {
            RTC_TIME_LOW => self.now_ns(mtime) as u32,
            RTC_TIME_HIGH => {
                if self.has_latched_high {
                    self.time_high_latch
                } else {
                    (self.now_ns(mtime) >> 32) as u32
                }
            }
            RTC_ALARM_LOW => self.alarm_ns as u32,
            RTC_ALARM_HIGH => (self.alarm_ns >> 32) as u32,
            RTC_IRQ_ENABLED => u32::from(self.irq_enabled),
            RTC_ALARM_STATUS => u32::from(self.alarm_running),
            _ => 0,
        }
    }

    /// Reads a 32-bit MMIO register at `offset` (`TIME_LOW` latches upper 32 bits into `TIME_HIGH`).
    pub fn read_u32(&mut self, offset: u64, mtime: u64) -> u32 {
        self.poll_alarm(mtime);
        match offset {
            RTC_TIME_LOW => {
                let now = self.now_ns(mtime);
                self.time_high_latch = (now >> 32) as u32;
                self.has_latched_high = true;
                now as u32
            }
            RTC_TIME_HIGH => {
                if self.has_latched_high {
                    self.time_high_latch
                } else {
                    (self.now_ns(mtime) >> 32) as u32
                }
            }
            _ => self.peek_u32(offset, mtime),
        }
    }

    /// Writes a 32-bit MMIO register at `offset`.
    pub fn write_u32(&mut self, offset: u64, val: u32, mtime: u64) {
        match offset {
            RTC_TIME_LOW => {
                let desired_ns = ((self.time_high_write as u64) << 32) | (val as u64);
                self.epoch_ns =
                    desired_ns.wrapping_sub(mtime.wrapping_mul(NS_PER_MTIME_TICK));
                self.has_latched_high = false;
                self.poll_alarm(mtime);
            }
            RTC_TIME_HIGH => {
                self.time_high_write = val;
            }
            RTC_ALARM_LOW => {
                self.alarm_ns = ((self.alarm_high_staging as u64) << 32) | (val as u64);
                self.alarm_running = true;
                self.poll_alarm(mtime);
            }
            RTC_ALARM_HIGH => {
                // Buffer upper 32 bits only; live `alarm_ns` commits atomically upon `RTC_ALARM_LOW` write.
                self.alarm_high_staging = val;
            }
            RTC_IRQ_ENABLED => {
                self.irq_enabled = (val & 1) != 0;
            }
            RTC_CLEAR_ALARM => {
                self.alarm_running = false;
            }
            RTC_CLEAR_INTERRUPT => {
                self.irq_pending = false;
            }
            _ => {}
        }
    }
}
