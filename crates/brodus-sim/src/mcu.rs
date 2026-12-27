use crate::ihex::{bytes_to_avr_words, parse_intel_hex};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Verified 4-line AVR Intel HEX firmware:
/// Sets DDRB.0=1, transmits "OK\n" to UDR0 (0x00C6), then toggles PORTB.0 in a delay loop.
pub const DEMO_AVR_HEX: &str = "\
:10000000209A0FE40093C6000BE40093C6000AE0B8
:100010000093C60001E015B1102715B923E0215067
:080020002030E9F70000F7CFE2
:00000001FF
";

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

/// Real 16-bit AVR8 Virtual Microcontroller core (ATmega328P subset):
/// R0..R31, SREG (Z/N/C), Flash program memory, GPIO (PINB=0x03, DDRB=0x04, PORTB=0x05),
/// UART TX (UDR0=0x00C6), and mixed-signal D/A Norton + A/D Schmitt trigger bridges.
#[derive(Debug, Clone)]
pub struct McuCore {
    pub clock_hz: f64,
    pub vdd: f64,
    pub regs: [u8; 32],
    pub sreg: u8, // bit 0 = C, bit 1 = Z, bit 2 = N
    pub ddr_b: u8,
    pub port_b: u8,
    pub pin_b_ext: u8,
    pub pc: usize, // word address in flash
    pub ticks: u64,
    pub halted: bool,
    pub uart_tx: Vec<u8>,
    pub flash: Vec<u16>,
    pub shadow_regs: BTreeMap<u32, u32>,
}

impl McuCore {
    pub fn from_intel_hex(hex: &str, clock_hz: f64) -> Result<Self, String> {
        let bytes = parse_intel_hex(hex)?;
        let flash = bytes_to_avr_words(&bytes);
        Ok(Self {
            clock_hz: clock_hz.max(1.0),
            vdd: 5.0,
            regs: [0; 32],
            sreg: 0,
            ddr_b: 0,
            port_b: 0,
            pin_b_ext: 0,
            pc: 0,
            ticks: 0,
            halted: false,
            uart_tx: Vec::new(),
            flash,
            shadow_regs: BTreeMap::new(),
        })
    }

    pub fn demo_avr_hex() -> &'static str {
        DEMO_AVR_HEX
    }

    /// Loads the verified built-in AVR Intel HEX firmware (UART "OK\n" + PORTB.0 blink).
    pub fn demo_blink_uart(_toggle_period_ticks: u32) -> Self {
        Self::from_intel_hex(DEMO_AVR_HEX, 1_000_000.0).expect("built-in AVR HEX is valid")
    }

    fn set_z(&mut self, z: bool) {
        if z {
            self.sreg |= 1 << 1;
        } else {
            self.sreg &= !(1 << 1);
        }
    }

    fn get_z(&self) -> bool {
        (self.sreg & (1 << 1)) != 0
    }

    fn read_io(&self, addr: u8) -> u8 {
        match addr {
            0x03 => (self.port_b & self.ddr_b) | (self.pin_b_ext & !self.ddr_b), // PINB
            0x04 => self.ddr_b,                                                  // DDRB
            0x05 => self.port_b,                                                 // PORTB
            _ => 0,
        }
    }

    fn write_io(&mut self, addr: u8, val: u8) {
        match addr {
            0x03 => self.port_b ^= val, // AVR PINB write toggles PORTB bits
            0x04 => self.ddr_b = val,
            0x05 => self.port_b = val,
            _ => {}
        }
    }

    fn read_data(&self, addr: u16) -> u8 {
        if addr < 32 {
            self.regs[addr as usize]
        } else if (0x20..0x60).contains(&addr) {
            self.read_io((addr - 0x20) as u8)
        } else {
            0
        }
    }

    fn write_data(&mut self, addr: u16, val: u8) {
        if addr < 32 {
            self.regs[addr as usize] = val;
        } else if (0x20..0x60).contains(&addr) {
            self.write_io((addr - 0x20) as u8, val);
        } else if addr == 0x00C6 {
            // ATmega328P UDR0 UART TX register
            self.uart_tx.push(val);
        }
    }

    /// Mixed-signal D/A bridge: returns `(v_thevenin, g_norton)` for GPIO bit `0..=7`.
    /// - Output pin: 25 Ohm driver to Vdd or GND
    /// - Input with internal pull-up (PORTB=1): 35 kOhm to Vdd
    /// - Input Hi-Z (PORTB=0): 10 MOhm to GND
    pub fn pin_drive(&self, bit: u8) -> (f64, f64) {
        let mask = 1u8 << (bit & 7);
        if (self.ddr_b & mask) != 0 {
            let v = if (self.port_b & mask) != 0 {
                self.vdd
            } else {
                0.0
            };
            (v, 1.0 / 25.0)
        } else if (self.port_b & mask) != 0 {
            (self.vdd, 1.0 / 35_000.0)
        } else {
            (0.0, 1.0 / 10_000_000.0)
        }
    }

    /// Mixed-signal A/D Schmitt trigger bridge (ATmega328P CMOS thresholds: 0.3*Vdd / 0.6*Vdd).
    pub fn sample_analog_pin(&mut self, bit: u8, voltage: f64) {
        let mask = 1u8 << (bit & 7);
        if voltage >= 0.6 * self.vdd {
            self.pin_b_ext |= mask;
        } else if voltage <= 0.3 * self.vdd {
            self.pin_b_ext &= !mask;
        }
    }

    /// Executes one 16-bit (or 32-bit LDS/STS) AVR instruction.
    pub fn step_instruction(&mut self) {
        if self.halted || self.pc >= self.flash.len() {
            self.halted = true;
            return;
        }
        let op = self.flash[self.pc];
        self.pc += 1;
        self.ticks += 1;

        if op == 0x0000 {
            // NOP
            return;
        }
        if (op & 0xF000) == 0xE000 {
            // LDI Rd, K
            let d = (((op >> 4) & 0xF) + 16) as usize;
            let k = (((op >> 4) & 0xF0) | (op & 0xF)) as u8;
            self.regs[d] = k;
        } else if (op & 0xF000) == 0x5000 {
            // SUBI Rd, K
            let d = (((op >> 4) & 0xF) + 16) as usize;
            let k = (((op >> 4) & 0xF0) | (op & 0xF)) as u8;
            let res = self.regs[d].wrapping_sub(k);
            self.regs[d] = res;
            self.set_z(res == 0);
        } else if (op & 0xF000) == 0x3000 {
            // CPI Rd, K
            let d = (((op >> 4) & 0xF) + 16) as usize;
            let k = (((op >> 4) & 0xF0) | (op & 0xF)) as u8;
            let res = self.regs[d].wrapping_sub(k);
            self.set_z(res == 0);
        } else if (op & 0xFC00) == 0x2400 {
            // EOR Rd, Rr
            let d = ((op >> 4) & 0x1F) as usize;
            let r = (((op >> 5) & 0x10) | (op & 0xF)) as usize;
            let res = self.regs[d] ^ self.regs[r];
            self.regs[d] = res;
            self.set_z(res == 0);
        } else if (op & 0xFC00) == 0x0C00 {
            // ADD Rd, Rr
            let d = ((op >> 4) & 0x1F) as usize;
            let r = (((op >> 5) & 0x10) | (op & 0xF)) as usize;
            let res = self.regs[d].wrapping_add(self.regs[r]);
            self.regs[d] = res;
            self.set_z(res == 0);
        } else if (op & 0xF800) == 0xB000 {
            // IN Rd, A
            let d = ((op >> 4) & 0x1F) as usize;
            let a = (((op >> 5) & 0x30) | (op & 0xF)) as u8;
            self.regs[d] = self.read_io(a);
        } else if (op & 0xF800) == 0xB800 {
            // OUT A, Rr
            let r = ((op >> 4) & 0x1F) as usize;
            let a = (((op >> 5) & 0x30) | (op & 0xF)) as u8;
            let val = self.regs[r];
            self.write_io(a, val);
        } else if (op & 0xFF00) == 0x9A00 {
            // SBI A, b
            let a = ((op >> 3) & 0x1F) as u8;
            let b = (op & 0x7) as u8;
            let cur = self.read_io(a);
            self.write_io(a, cur | (1 << b));
        } else if (op & 0xFF00) == 0x9800 {
            // CBI A, b
            let a = ((op >> 3) & 0x1F) as u8;
            let b = (op & 0x7) as u8;
            let cur = self.read_io(a);
            self.write_io(a, cur & !(1 << b));
        } else if (op & 0xFC07) == 0xF401 {
            // BRNE k (7-bit signed offset)
            let raw = ((op >> 3) & 0x7F) as i8;
            let k = if (raw & 0x40) != 0 {
                (raw | !0x7F) as isize
            } else {
                raw as isize
            };
            if !self.get_z() {
                self.pc = (self.pc as isize + k).max(0) as usize;
            }
        } else if (op & 0xF000) == 0xC000 {
            // RJMP k (12-bit signed offset)
            let raw = (op & 0xFFF) as i16;
            let k = if (raw & 0x800) != 0 {
                (raw | !0xFFF) as isize
            } else {
                raw as isize
            };
            self.pc = (self.pc as isize + k).max(0) as usize;
        } else if (op & 0xFE0F) == 0x9000 {
            // LDS Rd, k16 (2-word)
            let d = ((op >> 4) & 0x1F) as usize;
            if self.pc < self.flash.len() {
                let k16 = self.flash[self.pc];
                self.pc += 1;
                self.regs[d] = self.read_data(k16);
            }
        } else if (op & 0xFE0F) == 0x9200 {
            // STS k16, Rr (2-word)
            let r = ((op >> 4) & 0x1F) as usize;
            if self.pc < self.flash.len() {
                let k16 = self.flash[self.pc];
                self.pc += 1;
                let val = self.regs[r];
                self.write_data(k16, val);
            }
        }
    }

    pub fn run(&mut self, total_instructions: u64, sample_stride: u64) -> McuSimResult {
        let stride = sample_stride.max(1);
        let mut samples = Vec::new();
        for step in 0..total_instructions {
            self.step_instruction();
            if step % stride == 0 {
                let pin_b = (self.port_b & self.ddr_b) | (self.pin_b_ext & !self.ddr_b);
                samples.push(McuTraceSample {
                    tick: self.ticks,
                    time_s: self.ticks as f64 / self.clock_hz,
                    port_b: self.port_b,
                    pin_b,
                });
            }
            if self.halted {
                break;
            }
        }
        McuSimResult {
            clock_hz: self.clock_hz,
            total_ticks: self.ticks,
            uart_output: String::from_utf8_lossy(&self.uart_tx).to_string(),
            samples,
        }
    }
}
