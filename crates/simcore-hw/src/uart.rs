//! NS16550A-compatible Universal Asynchronous Receiver/Transmitter (`uart.rs`).
//!
//! Mapped at [`UART0_BASE`](crate::UART0_BASE) (`0x1000_0000`) with IRQ [`UART0_IRQ`](crate::UART0_IRQ) (`10`).
//! Implements the byte-addressed 16550A programming model used by QEMU `virt`,
//! OpenSBI, Linux, xv6-riscv, and SimCore teaching labs.

use std::collections::VecDeque;

/// Line Status Register bit 0: Receiver Data Ready (`DR`).
pub const LSR_DATA_READY: u8 = 0x01;
/// Line Status Register bits 5 & 6: Transmitter Holding Register Empty (`THRE`) | Transmitter Empty (`TEMT`).
pub const LSR_THR_EMPTY: u8 = 0x20 | 0x40;

/// Interrupt Enable Register bit 0: Enable Received Data Available Interrupt.
pub const IER_RX_ENABLE: u8 = 0x01;
/// Interrupt Enable Register bit 1: Enable Transmitter Holding Register Empty Interrupt.
pub const IER_TX_ENABLE: u8 = 0x02;

/// Line Control Register bit 7: Divisor Latch Access Bit (`DLAB`).
pub const LCR_DLAB: u8 = 0x80;

/// Interrupt Identification Register value: No interrupt pending.
pub const IIR_NO_INT: u8 = 0x01;
/// Interrupt Identification Register value: THR empty interrupt pending.
pub const IIR_THRI: u8 = 0x02;
/// Interrupt Identification Register value: Receiver data available interrupt pending.
pub const IIR_RDI: u8 = 0x04;

/// NS16550A UART controller with RX FIFO, TX incremental drain buffer, and full TX history.
#[derive(Debug, Clone)]
pub struct Uart16550 {
    rx_fifo: VecDeque<u8>,
    tx_pending: Vec<u8>,
    tx_history: Vec<u8>,
    ier: u8,
    fcr: u8,
    lcr: u8,
    mcr: u8,
    msr: u8,
    scr: u8,
    dll: u8,
    dlm: u8,
    thr_ipending: bool,
}

impl Default for Uart16550 {
    fn default() -> Self {
        Self::new()
    }
}

impl Uart16550 {
    /// Creates a freshly reset 16550A UART controller.
    pub fn new() -> Self {
        Self {
            rx_fifo: VecDeque::new(),
            tx_pending: Vec::new(),
            tx_history: Vec::new(),
            ier: 0,
            fcr: 0,
            lcr: 0x03, // Default 8N1 framing
            mcr: 0,
            msr: 0xB0, // DCD | DSR | CTS asserted
            scr: 0,
            dll: 0x01, // Default baud divisor 38400 @ 3.6864 MHz -> 6 or 1
            dlm: 0x00,
            thr_ipending: false,
        }
    }

    /// Resets UART registers and FIFOs back to power-on state.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    #[inline]
    fn dlab(&self) -> bool {
        (self.lcr & LCR_DLAB) != 0
    }

    /// Reads an 8-bit register at `offset` (`0..8`), performing architectural side effects
    /// (popping RX FIFO on `RBR` read, acknowledging `THRI` on `IIR` read).
    pub fn read_reg(&mut self, offset: u64) -> u8 {
        match offset {
            0 => {
                if self.dlab() {
                    self.dll
                } else {
                    self.rx_fifo.pop_front().unwrap_or(0)
                }
            }
            1 => {
                if self.dlab() {
                    self.dlm
                } else {
                    self.ier
                }
            }
            2 => {
                let fifo_bits = if (self.fcr & 0x01) != 0 { 0xC0 } else { 0x00 };
                if (self.ier & IER_RX_ENABLE) != 0 && !self.rx_fifo.is_empty() {
                    fifo_bits | IIR_RDI
                } else if (self.ier & IER_TX_ENABLE) != 0 && self.thr_ipending {
                    self.thr_ipending = false;
                    fifo_bits | IIR_THRI
                } else {
                    fifo_bits | IIR_NO_INT
                }
            }
            3 => self.lcr,
            4 => self.mcr,
            5 => self.lsr(),
            6 => self.msr,
            7 => self.scr,
            _ => 0,
        }
    }

    /// Reads an 8-bit register at `offset` WITHOUT mutating FIFOs or interrupt flags.
    pub fn peek_reg(&self, offset: u64) -> u8 {
        match offset {
            0 => {
                if self.dlab() {
                    self.dll
                } else {
                    self.rx_fifo.front().copied().unwrap_or(0)
                }
            }
            1 => {
                if self.dlab() {
                    self.dlm
                } else {
                    self.ier
                }
            }
            2 => {
                let fifo_bits = if (self.fcr & 0x01) != 0 { 0xC0 } else { 0x00 };
                if (self.ier & IER_RX_ENABLE) != 0 && !self.rx_fifo.is_empty() {
                    fifo_bits | IIR_RDI
                } else if (self.ier & IER_TX_ENABLE) != 0 && self.thr_ipending {
                    fifo_bits | IIR_THRI
                } else {
                    fifo_bits | IIR_NO_INT
                }
            }
            3 => self.lcr,
            4 => self.mcr,
            5 => self.lsr(),
            6 => self.msr,
            7 => self.scr,
            _ => 0,
        }
    }

    /// Writes an 8-bit register at `offset` (`0..8`).
    pub fn write_reg(&mut self, offset: u64, val: u8) {
        match offset {
            0 => {
                if self.dlab() {
                    self.dll = val;
                } else {
                    self.tx_pending.push(val);
                    self.tx_history.push(val);
                    if (self.ier & IER_TX_ENABLE) != 0 {
                        self.thr_ipending = true;
                    }
                }
            }
            1 => {
                if self.dlab() {
                    self.dlm = val;
                } else {
                    let prev_ier = self.ier;
                    self.ier = val & 0x0F;
                    if (self.ier & IER_TX_ENABLE) == 0 {
                        self.thr_ipending = false;
                    } else if (prev_ier & IER_TX_ENABLE) == 0 {
                        // Enabling THRI when THR is already empty raises THRE interrupt.
                        self.thr_ipending = true;
                    }
                }
            }
            2 => {
                self.fcr = val;
                if (val & 0x02) != 0 {
                    self.rx_fifo.clear();
                }
                if (val & 0x04) != 0 {
                    self.thr_ipending = false;
                }
            }
            3 => self.lcr = val,
            4 => self.mcr = val,
            5 => {} // LSR is read-only
            6 => self.msr = val,
            7 => self.scr = val,
            _ => {}
        }
    }

    /// Computes the current Line Status Register (`LSR`) value.
    #[inline]
    pub fn lsr(&self) -> u8 {
        let mut status = LSR_THR_EMPTY;
        if !self.rx_fifo.is_empty() {
            status |= LSR_DATA_READY;
        }
        status
    }

    /// Enqueues host/user input bytes into the UART RX FIFO.
    pub fn push_rx(&mut self, bytes: &[u8]) {
        self.rx_fifo.extend(bytes.iter().copied());
    }

    /// Returns the number of unread bytes currently waiting in the RX FIFO.
    #[inline]
    pub fn rx_len(&self) -> usize {
        self.rx_fifo.len()
    }

    /// Drains and returns newly transmitted bytes since the previous `take_tx` call.
    ///
    /// Note: [`tx_history`](Self::tx_history) and [`tx_string`](Self::tx_string) retain the complete output log.
    pub fn take_tx(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.tx_pending)
    }

    /// Returns the complete history of bytes written to `THR` since creation or reset.
    #[inline]
    pub fn tx_history(&self) -> &[u8] {
        &self.tx_history
    }

    /// Formats the complete TX history as UTF-8 (lossily replacing invalid sequences).
    pub fn tx_string(&self) -> String {
        String::from_utf8_lossy(&self.tx_history).into_owned()
    }

    /// Returns `true` if the UART interrupt line (`UART0_IRQ = 10`) is currently asserted.
    #[inline]
    pub fn has_interrupt(&self) -> bool {
        let rx_irq = (self.ier & IER_RX_ENABLE) != 0 && !self.rx_fifo.is_empty();
        let tx_irq = (self.ier & IER_TX_ENABLE) != 0 && self.thr_ipending;
        rx_irq || tx_irq
    }
}
