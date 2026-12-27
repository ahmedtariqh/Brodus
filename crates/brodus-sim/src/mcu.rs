use serde::{Deserialize, Serialize};

/// Virtual MCU instruction set for Proteus-VSM-style firmware & peripheral co-simulation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum McuInstr {
    SetDdrB(u8),
    WritePortB(u8),
    TogglePortB(u8),
    UartSend(u8),
    DelayTicks(u32),
    Jump(usize),
    Halt,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McuTraceSample {
    pub tick: u64,
    pub time_s: f64,
    pub port_b: u8,
    pub pin_b: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McuSimResult {
    pub clock_hz: f64,
    pub total_ticks: u64,
    pub uart_output: String,
    pub samples: Vec<McuTraceSample>,
}

/// Cycle-stepped Virtual MCU core (GPIO DDRB/PORTB/PINB, Timer, UART TX, mixed-signal bridge).
#[derive(Debug, Clone)]
pub struct McuCore {
    pub clock_hz: f64,
    pub vdd: f64,
    pub ddr_b: u8,
    pub port_b: u8,
    pub pin_b_ext: u8,
    pub pc: usize,
    pub wait_ticks: u32,
    pub ticks: u64,
    pub halted: bool,
    pub uart_tx: Vec<u8>,
    pub program: Vec<McuInstr>,
}

impl McuCore {
    pub fn new(clock_hz: f64, program: Vec<McuInstr>) -> Self {
        Self {
            clock_hz,
            vdd: 5.0,
            ddr_b: 0,
            port_b: 0,
            pin_b_ext: 0,
            pc: 0,
            wait_ticks: 0,
            ticks: 0,
            halted: false,
            uart_tx: Vec::new(),
            program,
        }
    }

    /// Demo firmware: configures PB0 as output, sends "BRODUS\n" over UART, and toggles PB0.
    pub fn demo_blink_uart(toggle_period_ticks: u32) -> Self {
        let mut prog = vec![McuInstr::SetDdrB(0x01)];
        for &b in b"BRODUS\n" {
            prog.push(McuInstr::UartSend(b));
        }
        let loop_start = prog.len();
        prog.push(McuInstr::TogglePortB(0x01));
        prog.push(McuInstr::DelayTicks(toggle_period_ticks));
        prog.push(McuInstr::Jump(loop_start));
        Self::new(1_000_000.0, prog)
    }

    /// Digital-to-analog bridge for a GPIO pin on Port B.
    pub fn pin_voltage(&self, bit: u8) -> f64 {
        let mask = 1u8 << (bit & 7);
        if (self.ddr_b & mask) != 0 {
            if (self.port_b & mask) != 0 {
                self.vdd
            } else {
                0.0
            }
        } else if (self.pin_b_ext & mask) != 0 {
            self.vdd
        } else {
            0.0
        }
    }

    /// Analog-to-digital bridge with CMOS Schmitt thresholds (V_IL=0.8V, V_IH=2.0V).
    pub fn sample_analog_pin(&mut self, bit: u8, voltage: f64) {
        let mask = 1u8 << (bit & 7);
        if voltage >= 2.0 {
            self.pin_b_ext |= mask;
        } else if voltage <= 0.8 {
            self.pin_b_ext &= !mask;
        }
    }

    pub fn step_tick(&mut self) {
        if self.halted {
            return;
        }
        self.ticks += 1;
        if self.wait_ticks > 0 {
            self.wait_ticks -= 1;
            return;
        }
        if self.pc >= self.program.len() {
            self.halted = true;
            return;
        }
        match self.program[self.pc].clone() {
            McuInstr::SetDdrB(v) => {
                self.ddr_b = v;
                self.pc += 1;
            }
            McuInstr::WritePortB(v) => {
                self.port_b = v;
                self.pc += 1;
            }
            McuInstr::TogglePortB(mask) => {
                self.port_b ^= mask;
                self.pc += 1;
            }
            McuInstr::UartSend(byte) => {
                self.uart_tx.push(byte);
                self.pc += 1;
            }
            McuInstr::DelayTicks(n) => {
                self.wait_ticks = n.saturating_sub(1);
                self.pc += 1;
            }
            McuInstr::Jump(target) => {
                self.pc = target;
            }
            McuInstr::Halt => {
                self.halted = true;
            }
        }
    }

    pub fn run(&mut self, total_ticks: u64, sample_stride: u64) -> McuSimResult {
        let stride = sample_stride.max(1);
        let mut samples = Vec::new();
        for _ in 0..total_ticks {
            self.step_tick();
            if self.ticks % stride == 0 {
                let effective_pin = (self.port_b & self.ddr_b) | (self.pin_b_ext & !self.ddr_b);
                samples.push(McuTraceSample {
                    tick: self.ticks,
                    time_s: self.ticks as f64 / self.clock_hz,
                    port_b: self.port_b,
                    pin_b: effective_pin,
                });
            }
        }
        McuSimResult {
            clock_hz: self.clock_hz,
            total_ticks: self.ticks,
            uart_output: String::from_utf8_lossy(&self.uart_tx).into_owned(),
            samples,
        }
    }
}
