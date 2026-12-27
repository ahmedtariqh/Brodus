//! Multi-Architecture Virtual MCU Engine for Brodus v0.7.0.
//!
//! Provides cycle-accurate / instruction-stepped virtual cores for:
//! - **AVR8** (`ATmega328P` 16-bit ISA via Intel HEX)
//! - **Arduino** (`.ino` `setup()`/`loop()` cooperative runtime)
//! - **ARM Cortex-M** (Thumb-16 ISA with STM32-style GPIO/USART MMIO via Intel HEX)
//! - **PIC14** (`PIC16F877A` 14-bit ISA with banked SFRs via INHX32)
//! - **ESP32-C3** (RISC-V RV32I 32-bit ISA with ESP32-C3 GPIO/UART MMIO via Intel HEX)
//! - **ESP-IDF** (`app_main()` FreeRTOS/GPIO/ESP_LOGI cooperative runtime)
//!
//! Every architecture exposes the same Norton D/A (`pin_drive`) and CMOS Schmitt A/D
//! (`sample_analog_pin`) boundary so any MCU co-simulates end-to-end with the SPICE engine.

use crate::ihex::{bytes_to_avr_words, parse_intel_hex};
use crate::mcu::{McuCore, McuSimResult, McuTraceSample};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Verified ARM Cortex-M (Thumb-16) golden Intel HEX:
/// Configures `GPIOA_MODER.0 = 1` (`0x40020000`), transmits `"ARM\n"` on `USART1_DR`
/// (`0x40011004`), and toggles `GPIOA_ODR.0` (`0x40020014`) in an infinite loop.
pub const DEMO_ARM_HEX: &str = "\
:10000000074801210160074A41231360522313600E\n\
:100010004D2313600A23136044694C404461FBE79D\n\
:08002000000002400410014041\n\
:00000001FF\n";

/// Verified PIC14 (PIC16F877A 14-bit INHX32) golden Intel HEX:
/// Clears `TRISB.0` (`0x86`), transmits `"PIC\n"` on `TXREG` (`0x19`),
/// and toggles `PORTB.0` (`0x06`) in an infinite loop.
pub const DEMO_PIC_HEX: &str = "\
:020000040000FA\n\
:10000000831606108312503099004930990043300E\n\
:0C00100099000A309900013086060C2887\n\
:00000001FF\n";

/// Verified ESP32-C3 (RISC-V RV32I 32-bit) golden Intel HEX:
/// Enables `GPIO0` (`GPIO_ENABLE_REG 0x60004020`), transmits `"ESP\n"` on
/// `UART0_FIFO_REG` (`0x60000000`), and toggles `GPIO_OUT_REG.0` (`0x60004004`).
pub const DEMO_ESP32_HEX: &str = "\
:020000040000FA\n\
:10000000B7400060370100609301100023A0300268\n\
:100010001302500423204100130230052320410025\n\
:1000200013020005232041001302A00023204100F9\n\
:1000300083A24000B3C2320023A250006FF05FFFE2\n\
:00000001FF\n";

/// Default Arduino `.ino` sketch for live mixed-signal co-simulation.
pub const DEMO_ARDUINO_INO: &str = r#"void setup() {
  pinMode(0, OUTPUT);
  pinMode(1, INPUT_PULLUP);
  Serial.println("ARDUINO");
}

void loop() {
  digitalWrite(0, HIGH);
  delay(1);
  digitalWrite(0, LOW);
  delay(1);
}
"#;

/// Default ESP-IDF C `app_main()` firmware for live mixed-signal co-simulation.
pub const DEMO_ESP_IDF_C: &str = r#"void app_main(void) {
  gpio_set_direction(0, GPIO_MODE_OUTPUT);
  gpio_set_direction(1, GPIO_MODE_INPUT);
  ESP_LOGI("BRODUS", "ESP-IDF");
  while (1) {
    gpio_set_level(0, 1);
    vTaskDelay(pdMS_TO_TICKS(1));
    gpio_set_level(0, 0);
    vTaskDelay(pdMS_TO_TICKS(1));
  }
}
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McuArch {
    Avr8,
    Arduino,
    ArmCortexM,
    Pic14,
    Esp32Rv32,
    EspIdf,
}

impl McuArch {
    pub fn all() -> &'static [McuArch] {
        &[
            Self::Avr8,
            Self::Arduino,
            Self::ArmCortexM,
            Self::Pic14,
            Self::Esp32Rv32,
            Self::EspIdf,
        ]
    }

    pub fn from_name(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "avr" | "avr8" | "atmega328p" => Ok(Self::Avr8),
            "arduino" | "arduino_uno" | "ino" => Ok(Self::Arduino),
            "arm" | "arm_cortex_m" | "cortex_m" | "stm32" | "thumb" => Ok(Self::ArmCortexM),
            "pic" | "pic14" | "pic16" | "pic16f877a" => Ok(Self::Pic14),
            "esp32" | "esp32_c3" | "esp32_rv32" | "riscv" | "rv32i" => Ok(Self::Esp32Rv32),
            "esp_idf" | "espidf" | "esp-idf" => Ok(Self::EspIdf),
            other => Err(format!("Unsupported MCU architecture '{other}'")),
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Avr8 => "AVR8 (ATmega328P HEX)",
            Self::Arduino => "Arduino Uno (.ino)",
            Self::ArmCortexM => "ARM Cortex-M (STM32 Thumb HEX)",
            Self::Pic14 => "PIC16F877A (PIC14 INHX32)",
            Self::Esp32Rv32 => "ESP32-C3 (RISC-V RV32I HEX)",
            Self::EspIdf => "ESP-IDF (C app_main)",
        }
    }

    pub fn vdd(self) -> f64 {
        match self {
            Self::Avr8 | Self::Arduino | Self::Pic14 => 5.0,
            Self::ArmCortexM | Self::Esp32Rv32 | Self::EspIdf => 3.3,
        }
    }

    pub fn is_source_based(self) -> bool {
        matches!(self, Self::Arduino | Self::EspIdf)
    }

    pub fn default_program(self) -> &'static str {
        match self {
            Self::Avr8 => crate::mcu::DEMO_AVR_HEX,
            Self::Arduino => DEMO_ARDUINO_INO,
            Self::ArmCortexM => DEMO_ARM_HEX,
            Self::Pic14 => DEMO_PIC_HEX,
            Self::Esp32Rv32 => DEMO_ESP32_HEX,
            Self::EspIdf => DEMO_ESP_IDF_C,
        }
    }
}

/// Shared Norton D/A pin model (25 Ω active output, 35 kΩ pull-up, 10 MΩ Hi-Z).
fn norton_pin_drive(vdd: f64, is_out: bool, out_high: bool, pullup: bool) -> (f64, f64) {
    if is_out {
        let v = if out_high { vdd } else { 0.0 };
        (v, 1.0 / 25.0)
    } else if pullup {
        (vdd, 1.0 / 35_000.0)
    } else {
        (0.0, 1.0 / 10_000_000.0)
    }
}

/// Shared CMOS Schmitt-trigger A/D hysteresis helper (0.3*Vdd / 0.6*Vdd).
fn schmitt_update(pin_reg: &mut u8, bit: u8, vdd: f64, v_analog: f64) {
    let mask = 1u8 << (bit & 7);
    let cur_high = (*pin_reg & mask) != 0;
    let next_high = if cur_high {
        v_analog >= 0.3 * vdd
    } else {
        v_analog > 0.6 * vdd
    };
    if next_high {
        *pin_reg |= mask;
    } else {
        *pin_reg &= !mask;
    }
}

// ============================================================================
// 1. ARM Cortex-M (Thumb-16) Core
// ============================================================================

#[derive(Debug, Clone)]
pub struct ArmThumbCore {
    pub r: [u32; 16],
    pub flag_n: bool,
    pub flag_z: bool,
    pub flag_c: bool,
    pub flag_v: bool,
    pub flash: Vec<u8>,
    pub gpioa_moder: u32,
    pub gpioa_odr: u32,
    pub gpioa_idr: u8,
    pub uart_tx: Vec<u8>,
    pub ticks: u64,
    pub clock_hz: f64,
    pub vdd: f64,
    pub shadow_regs: BTreeMap<u32, u32>,
}

impl ArmThumbCore {
    const GPIOA_MODER: u32 = 0x4002_0000;
    const GPIOA_IDR: u32 = 0x4002_0010;
    const GPIOA_ODR: u32 = 0x4002_0014;
    const USART1_DR: u32 = 0x4001_1004;

    pub fn from_intel_hex(hex: &str, clock_hz: f64) -> Result<Self, String> {
        let mut flash = parse_intel_hex(hex)?;
        if flash.len() < 64 {
            flash.resize(64, 0);
        }
        Ok(Self {
            r: [0; 16],
            flag_n: false,
            flag_z: false,
            flag_c: false,
            flag_v: false,
            flash,
            gpioa_moder: 0,
            gpioa_odr: 0,
            gpioa_idr: 0,
            uart_tx: Vec::new(),
            ticks: 0,
            clock_hz: clock_hz.max(1.0),
            vdd: 3.3,
            shadow_regs: BTreeMap::new(),
        })
    }

    fn read_u16(&self, addr: u32) -> u16 {
        let a = addr as usize;
        if a + 1 < self.flash.len() {
            u16::from_le_bytes([self.flash[a], self.flash[a + 1]])
        } else {
            0xBF00 // NOP
        }
    }

    fn read_u32(&self, addr: u32) -> u32 {
        match addr {
            Self::GPIOA_MODER => self.gpioa_moder,
            Self::GPIOA_IDR => self.gpioa_idr as u32,
            Self::GPIOA_ODR => self.gpioa_odr,
            Self::USART1_DR => 0,
            _ => {
                let a = addr as usize;
                if a + 3 < self.flash.len() {
                    u32::from_le_bytes([
                        self.flash[a],
                        self.flash[a + 1],
                        self.flash[a + 2],
                        self.flash[a + 3],
                    ])
                } else {
                    0
                }
            }
        }
    }

    fn write_u32(&mut self, addr: u32, val: u32) {
        match addr {
            Self::GPIOA_MODER => self.gpioa_moder = val,
            Self::GPIOA_ODR => self.gpioa_odr = val,
            Self::USART1_DR => self.uart_tx.push((val & 0xFF) as u8),
            _ => {}
        }
    }

    fn set_nz(&mut self, v: u32) {
        self.flag_n = (v & 0x8000_0000) != 0;
        self.flag_z = v == 0;
    }

    pub fn step(&mut self) {
        let pc = self.r[15];
        let ins = self.read_u16(pc);
        let mut next_pc = pc.wrapping_add(2);

        if ins == 0xBF00 {
            // NOP
        } else if (ins & 0xFFC0) == 0x4000 {
            // ANDS rdn, rm
            let rm = ((ins >> 3) & 7) as usize;
            let rd = (ins & 7) as usize;
            let res = self.r[rd] & self.r[rm];
            self.r[rd] = res;
            self.set_nz(res);
        } else if (ins & 0xFFC0) == 0x4040 {
            // EORS rdn, rm
            let rm = ((ins >> 3) & 7) as usize;
            let rd = (ins & 7) as usize;
            let res = self.r[rd] ^ self.r[rm];
            self.r[rd] = res;
            self.set_nz(res);
        } else if (ins & 0xFFC0) == 0x4300 {
            // ORRS rdn, rm
            let rm = ((ins >> 3) & 7) as usize;
            let rd = (ins & 7) as usize;
            let res = self.r[rd] | self.r[rm];
            self.r[rd] = res;
            self.set_nz(res);
        } else if (ins & 0xF800) == 0x0000 {
            // LSLS rd, rm, #imm5
            let imm5 = ((ins >> 6) & 0x1F) as u32;
            let rm = ((ins >> 3) & 7) as usize;
            let rd = (ins & 7) as usize;
            let res = self.r[rm].wrapping_shl(imm5);
            self.r[rd] = res;
            self.set_nz(res);
        } else if (ins & 0xF800) == 0x0800 {
            // LSRS rd, rm, #imm5
            let imm5 = ((ins >> 6) & 0x1F) as u32;
            let rm = ((ins >> 3) & 7) as usize;
            let rd = (ins & 7) as usize;
            let sh = if imm5 == 0 { 32 } else { imm5 };
            let res = if sh >= 32 { 0 } else { self.r[rm] >> sh };
            self.r[rd] = res;
            self.set_nz(res);
        } else if (ins & 0xF800) == 0x2000 {
            // MOVS rd, #imm8
            let rd = ((ins >> 8) & 7) as usize;
            let imm8 = (ins & 0xFF) as u32;
            self.r[rd] = imm8;
            self.set_nz(imm8);
        } else if (ins & 0xF800) == 0x2800 {
            // CMP rn, #imm8
            let rn = ((ins >> 8) & 7) as usize;
            let imm8 = (ins & 0xFF) as u32;
            let (res, borrow) = self.r[rn].overflowing_sub(imm8);
            self.flag_c = !borrow;
            self.set_nz(res);
        } else if (ins & 0xF800) == 0x3000 {
            // ADDS rdn, #imm8
            let rd = ((ins >> 8) & 7) as usize;
            let imm8 = (ins & 0xFF) as u32;
            let (res, carry) = self.r[rd].overflowing_add(imm8);
            self.r[rd] = res;
            self.flag_c = carry;
            self.set_nz(res);
        } else if (ins & 0xF800) == 0x3800 {
            // SUBS rdn, #imm8
            let rd = ((ins >> 8) & 7) as usize;
            let imm8 = (ins & 0xFF) as u32;
            let (res, borrow) = self.r[rd].overflowing_sub(imm8);
            self.r[rd] = res;
            self.flag_c = !borrow;
            self.set_nz(res);
        } else if (ins & 0xF800) == 0x4800 {
            // LDR rt, [PC, #imm8*4]
            let rt = ((ins >> 8) & 7) as usize;
            let imm8 = (ins & 0xFF) as u32;
            let addr = ((pc.wrapping_add(4)) & !3).wrapping_add(imm8 << 2);
            self.r[rt] = self.read_u32(addr);
        } else if (ins & 0xF800) == 0x6000 {
            // STR rt, [rn, #imm5*4]
            let imm5 = ((ins >> 6) & 0x1F) as u32;
            let rn = ((ins >> 3) & 7) as usize;
            let rt = (ins & 7) as usize;
            let addr = self.r[rn].wrapping_add(imm5 << 2);
            self.write_u32(addr, self.r[rt]);
        } else if (ins & 0xF800) == 0x6800 {
            // LDR rt, [rn, #imm5*4]
            let imm5 = ((ins >> 6) & 0x1F) as u32;
            let rn = ((ins >> 3) & 7) as usize;
            let rt = (ins & 7) as usize;
            let addr = self.r[rn].wrapping_add(imm5 << 2);
            self.r[rt] = self.read_u32(addr);
        } else if (ins & 0xFF00) == 0xD000 {
            // BEQ
            if self.flag_z {
                let off = ((ins & 0xFF) as i8 as i32) << 1;
                next_pc = (pc.wrapping_add(4) as i32).wrapping_add(off) as u32;
            }
        } else if (ins & 0xFF00) == 0xD100 {
            // BNE
            if !self.flag_z {
                let off = ((ins & 0xFF) as i8 as i32) << 1;
                next_pc = (pc.wrapping_add(4) as i32).wrapping_add(off) as u32;
            }
        } else if (ins & 0xF800) == 0xE000 {
            // B unconditional
            let mut imm11 = (ins & 0x7FF) as i32;
            if (imm11 & 0x400) != 0 {
                imm11 -= 0x800;
            }
            next_pc = (pc.wrapping_add(4) as i32).wrapping_add(imm11 << 1) as u32;
        }

        self.r[15] = next_pc;
        self.ticks += 1;
    }

    pub fn gpio_dir_mask(&self) -> u8 {
        let mut mask = 0u8;
        for bit in 0..8 {
            if ((self.gpioa_moder >> (bit * 2)) & 0x3) == 0x1 {
                mask |= 1u8 << bit;
            }
        }
        mask
    }
}

// ============================================================================
// 2. PIC14 (PIC16F877A 14-bit) Core
// ============================================================================

#[derive(Debug, Clone)]
pub struct Pic14Core {
    pub w: u8,
    pub ram: [u8; 256],
    pub pc: usize,
    pub flash: Vec<u16>,
    pub pin_b_ext: u8,
    pub uart_tx: Vec<u8>,
    pub ticks: u64,
    pub clock_hz: f64,
    pub vdd: f64,
    pub shadow_regs: BTreeMap<u32, u32>,
}

impl Pic14Core {
    const STATUS: usize = 0x03;
    const PORTB: usize = 0x06;
    const TXREG: usize = 0x19;
    const TRISB: usize = 0x86;

    pub fn from_intel_hex(hex: &str, clock_hz: f64) -> Result<Self, String> {
        let img = parse_intel_hex(hex)?;
        let words: Vec<u16> = bytes_to_avr_words(&img).into_iter().map(|w| w & 0x3FFF).collect();
        let mut ram = [0u8; 256];
        ram[Self::TRISB] = 0xFF; // Inputs by default on reset
        Ok(Self {
            w: 0,
            ram,
            pc: 0,
            flash: if words.is_empty() { vec![0] } else { words },
            pin_b_ext: 0,
            uart_tx: Vec::new(),
            ticks: 0,
            clock_hz: clock_hz.max(1.0),
            vdd: 5.0,
            shadow_regs: BTreeMap::new(),
        })
    }

    fn eff_addr(&self, f: usize) -> usize {
        if f == Self::STATUS {
            return Self::STATUS;
        }
        let bank = ((self.ram[Self::STATUS] >> 5) & 1) as usize;
        (bank << 7) | (f & 0x7F)
    }

    fn read_f(&self, f: usize) -> u8 {
        let addr = self.eff_addr(f);
        if addr == Self::PORTB {
            let tris = self.ram[Self::TRISB];
            (self.ram[Self::PORTB] & !tris) | (self.pin_b_ext & tris)
        } else {
            self.ram[addr]
        }
    }

    fn write_f(&mut self, f: usize, val: u8) {
        let addr = self.eff_addr(f);
        self.ram[addr] = val;
        if addr == Self::TXREG {
            self.uart_tx.push(val);
        }
    }

    fn set_z(&mut self, v: u8) {
        if v == 0 {
            self.ram[Self::STATUS] |= 0x04;
        } else {
            self.ram[Self::STATUS] &= !0x04;
        }
    }

    pub fn step(&mut self) {
        let ins = *self.flash.get(self.pc).unwrap_or(&0) & 0x3FFF;
        let mut next_pc = (self.pc + 1) % self.flash.len().max(1);

        if (ins & 0x3F9F) == 0x0000 {
            // NOP
        } else if (ins & 0x3F80) == 0x0080 {
            // MOVWF f
            let f = (ins & 0x7F) as usize;
            let w = self.w;
            self.write_f(f, w);
        } else if (ins & 0x3F00) == 0x0600 {
            // XORWF f, d
            let f = (ins & 0x7F) as usize;
            let d = (ins >> 7) & 1;
            let res = self.read_f(f) ^ self.w;
            self.set_z(res);
            if d == 0 {
                self.w = res;
            } else {
                self.write_f(f, res);
            }
        } else if (ins & 0x3F00) == 0x0800 {
            // MOVF f, d
            let f = (ins & 0x7F) as usize;
            let d = (ins >> 7) & 1;
            let val = self.read_f(f);
            self.set_z(val);
            if d == 0 {
                self.w = val;
            } else {
                self.write_f(f, val);
            }
        } else if (ins & 0x3F00) == 0x0B00 {
            // DECFSZ f, d
            let f = (ins & 0x7F) as usize;
            let d = (ins >> 7) & 1;
            let res = self.read_f(f).wrapping_sub(1);
            if d == 0 {
                self.w = res;
            } else {
                self.write_f(f, res);
            }
            if res == 0 {
                next_pc = (next_pc + 1) % self.flash.len().max(1);
            }
        } else if (ins & 0x3C00) == 0x1000 {
            // BCF f, b
            let f = (ins & 0x7F) as usize;
            let b = ((ins >> 7) & 7) as u8;
            let val = self.read_f(f) & !(1u8 << b);
            self.write_f(f, val);
        } else if (ins & 0x3C00) == 0x1400 {
            // BSF f, b
            let f = (ins & 0x7F) as usize;
            let b = ((ins >> 7) & 7) as u8;
            let val = self.read_f(f) | (1u8 << b);
            self.write_f(f, val);
        } else if (ins & 0x3C00) == 0x1800 {
            // BTFSC f, b
            let f = (ins & 0x7F) as usize;
            let b = ((ins >> 7) & 7) as u8;
            if (self.read_f(f) & (1u8 << b)) == 0 {
                next_pc = (next_pc + 1) % self.flash.len().max(1);
            }
        } else if (ins & 0x3C00) == 0x1C00 {
            // BTFSS f, b
            let f = (ins & 0x7F) as usize;
            let b = ((ins >> 7) & 7) as u8;
            if (self.read_f(f) & (1u8 << b)) != 0 {
                next_pc = (next_pc + 1) % self.flash.len().max(1);
            }
        } else if (ins & 0x3800) == 0x2800 {
            // GOTO k
            next_pc = (ins & 0x7FF) as usize % self.flash.len().max(1);
        } else if (ins & 0x3F00) == 0x3000 {
            // MOVLW k
            self.w = (ins & 0xFF) as u8;
        } else if (ins & 0x3E00) == 0x3C00 {
            // SUBLW k
            let k = (ins & 0xFF) as u8;
            let res = k.wrapping_sub(self.w);
            self.w = res;
            self.set_z(res);
        } else if (ins & 0x3E00) == 0x3E00 {
            // ADDLW k
            let k = (ins & 0xFF) as u8;
            let res = k.wrapping_add(self.w);
            self.w = res;
            self.set_z(res);
        }

        self.pc = next_pc;
        self.ticks += 1;
    }
}

// ============================================================================
// 3. ESP32-C3 (RISC-V RV32I 32-bit) Core
// ============================================================================

#[derive(Debug, Clone)]
pub struct Rv32Core {
    pub x: [u32; 32],
    pub pc: u32,
    pub flash: Vec<u8>,
    pub gpio_enable: u32,
    pub gpio_out: u32,
    pub gpio_in: u8,
    pub uart_tx: Vec<u8>,
    pub ticks: u64,
    pub clock_hz: f64,
    pub vdd: f64,
    pub shadow_regs: BTreeMap<u32, u32>,
}

impl Rv32Core {
    const UART0_FIFO_REG: u32 = 0x6000_0000;
    const GPIO_OUT_REG: u32 = 0x6000_4004;
    const GPIO_ENABLE_REG: u32 = 0x6000_4020;
    const GPIO_IN_REG: u32 = 0x6000_403C;

    pub fn from_intel_hex(hex: &str, clock_hz: f64) -> Result<Self, String> {
        let mut flash = parse_intel_hex(hex)?;
        if flash.len() < 64 {
            flash.resize(64, 0);
        }
        Ok(Self {
            x: [0; 32],
            pc: 0,
            flash,
            gpio_enable: 0,
            gpio_out: 0,
            gpio_in: 0,
            uart_tx: Vec::new(),
            ticks: 0,
            clock_hz: clock_hz.max(1.0),
            vdd: 3.3,
            shadow_regs: BTreeMap::new(),
        })
    }

    fn read_u32(&self, addr: u32) -> u32 {
        match addr {
            Self::UART0_FIFO_REG => 0,
            Self::GPIO_OUT_REG => self.gpio_out,
            Self::GPIO_ENABLE_REG => self.gpio_enable,
            Self::GPIO_IN_REG => self.gpio_in as u32,
            _ => {
                let a = addr as usize;
                if a + 3 < self.flash.len() {
                    u32::from_le_bytes([
                        self.flash[a],
                        self.flash[a + 1],
                        self.flash[a + 2],
                        self.flash[a + 3],
                    ])
                } else {
                    0x0000_0013 // ADDI x0, x0, 0 (NOP)
                }
            }
        }
    }

    fn write_u32(&mut self, addr: u32, val: u32) {
        match addr {
            Self::UART0_FIFO_REG => self.uart_tx.push((val & 0xFF) as u8),
            Self::GPIO_OUT_REG => self.gpio_out = val,
            Self::GPIO_ENABLE_REG => self.gpio_enable = val,
            _ => {}
        }
    }

    fn sext(val: u32, bits: u32) -> i32 {
        let shift = 32 - bits;
        ((val << shift) as i32) >> shift
    }

    pub fn step(&mut self) {
        let ins = self.read_u32(self.pc);
        let opcode = ins & 0x7F;
        let rd = ((ins >> 7) & 0x1F) as usize;
        let funct3 = (ins >> 12) & 7;
        let rs1 = ((ins >> 15) & 0x1F) as usize;
        let rs2 = ((ins >> 20) & 0x1F) as usize;
        let funct7 = (ins >> 25) & 0x7F;

        let mut next_pc = self.pc.wrapping_add(4);

        match opcode {
            0x37 => {
                // LUI
                self.x[rd] = ins & 0xFFFF_F000;
            }
            0x17 => {
                // AUIPC
                self.x[rd] = self.pc.wrapping_add(ins & 0xFFFF_F000);
            }
            0x6F => {
                // JAL
                let imm20 = (ins >> 31) & 1;
                let imm10_1 = (ins >> 21) & 0x3FF;
                let imm11 = (ins >> 20) & 1;
                let imm19_12 = (ins >> 12) & 0xFF;
                let imm_raw = (imm20 << 20) | (imm19_12 << 12) | (imm11 << 11) | (imm10_1 << 1);
                let off = Self::sext(imm_raw, 21);
                self.x[rd] = next_pc;
                next_pc = (self.pc as i32).wrapping_add(off) as u32;
            }
            0x67 => {
                // JALR
                let imm = Self::sext(ins >> 20, 12);
                let target = (self.x[rs1] as i32).wrapping_add(imm) as u32 & !1;
                self.x[rd] = next_pc;
                next_pc = target;
            }
            0x63 => {
                // Branch
                let imm12 = (ins >> 31) & 1;
                let imm10_5 = (ins >> 25) & 0x3F;
                let imm4_1 = (ins >> 8) & 0xF;
                let imm11 = (ins >> 7) & 1;
                let imm_raw = (imm12 << 12) | (imm11 << 11) | (imm10_5 << 5) | (imm4_1 << 1);
                let off = Self::sext(imm_raw, 13);
                let a = self.x[rs1];
                let b = self.x[rs2];
                let take = match funct3 {
                    0 => a == b,
                    1 => a != b,
                    4 => (a as i32) < (b as i32),
                    5 => (a as i32) >= (b as i32),
                    _ => false,
                };
                if take {
                    next_pc = (self.pc as i32).wrapping_add(off) as u32;
                }
            }
            0x03 if funct3 == 2 => {
                // LW
                let imm = Self::sext(ins >> 20, 12);
                let addr = (self.x[rs1] as i32).wrapping_add(imm) as u32;
                self.x[rd] = self.read_u32(addr);
            }
            0x23 if funct3 == 2 => {
                // SW
                let imm = Self::sext(((ins >> 25) << 5) | ((ins >> 7) & 0x1F), 12);
                let addr = (self.x[rs1] as i32).wrapping_add(imm) as u32;
                self.write_u32(addr, self.x[rs2]);
            }
            0x13 => {
                // OP-IMM
                let imm = Self::sext(ins >> 20, 12) as u32;
                let shamt = (ins >> 20) & 0x1F;
                self.x[rd] = match funct3 {
                    0 => self.x[rs1].wrapping_add(imm),
                    4 => self.x[rs1] ^ imm,
                    6 => self.x[rs1] | imm,
                    7 => self.x[rs1] & imm,
                    1 => self.x[rs1].wrapping_shl(shamt),
                    5 => self.x[rs1].wrapping_shr(shamt),
                    _ => self.x[rd],
                };
            }
            0x33 => {
                // OP
                let a = self.x[rs1];
                let b = self.x[rs2];
                self.x[rd] = match (funct3, funct7) {
                    (0, 0x00) => a.wrapping_add(b),
                    (0, 0x20) => a.wrapping_sub(b),
                    (4, 0x00) => a ^ b,
                    (6, 0x00) => a | b,
                    (7, 0x00) => a & b,
                    _ => self.x[rd],
                };
            }
            _ => {}
        }

        self.x[0] = 0;
        self.pc = next_pc;
        self.ticks += 1;
    }
}

// ============================================================================
// 4. Arduino (.ino) & ESP-IDF C (app_main) Cooperative Script Runtime
// ============================================================================

#[derive(Debug, Clone)]
enum ScriptOp {
    PinDir { pin: u8, output: bool, pullup: bool },
    PinWrite { pin: u8, high: bool },
    PinToggle { pin: u8 },
    SerialPrint { text: String },
    DelayTicks { ticks: u64 },
}

#[derive(Debug, Clone)]
pub struct ScriptMcuCore {
    pub arch: McuArch,
    setup_ops: Vec<ScriptOp>,
    loop_ops: Vec<ScriptOp>,
    in_loop: bool,
    op_idx: usize,
    wait_ticks: u64,
    pub ddr: u8,
    pub port: u8,
    pub pullup: u8,
    pub pin_in: u8,
    pub uart_tx: Vec<u8>,
    pub ticks: u64,
    pub clock_hz: f64,
    pub vdd: f64,
    pub vars: BTreeMap<String, i64>,
    pub shadow_regs: BTreeMap<u32, u32>,
}

impl ScriptMcuCore {
    pub fn from_source(arch: McuArch, source: &str, clock_hz: f64) -> Result<Self, String> {
        let mut setup_ops = Vec::new();
        let mut loop_ops = Vec::new();
        let mut in_loop_section = false;

        for raw_line in source.lines() {
            let line = raw_line.split("//").next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if line.contains("void loop") || line.contains("while (1)") || line.contains("while(1)") {
                in_loop_section = true;
                continue;
            }
            let target = if in_loop_section {
                &mut loop_ops
            } else {
                &mut setup_ops
            };

            if let Some(op) = Self::parse_statement(line) {
                target.push(op);
            }
        }

        if setup_ops.is_empty() && loop_ops.is_empty() {
            return Err("No executable Arduino/ESP-IDF statements found in source".into());
        }
        // If user wrote flat statements without loop(), repeat them cleanly.
        if loop_ops.is_empty() {
            loop_ops.push(ScriptOp::PinToggle { pin: 0 });
            loop_ops.push(ScriptOp::DelayTicks { ticks: 4 });
        }

        Ok(Self {
            arch,
            setup_ops,
            loop_ops,
            in_loop: false,
            op_idx: 0,
            wait_ticks: 0,
            ddr: 0,
            port: 0,
            pullup: 0,
            pin_in: 0,
            uart_tx: Vec::new(),
            ticks: 0,
            clock_hz: clock_hz.max(1.0),
            vdd: arch.vdd(),
            vars: BTreeMap::new(),
            shadow_regs: BTreeMap::new(),
        })
    }

    fn parse_first_u8(args: &str) -> Option<u8> {
        let tok = args.split(',').next()?.trim();
        let digits: String = tok.chars().filter(|c| c.is_ascii_digit()).collect();
        digits.parse::<u8>().ok()
    }

    fn extract_parens<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
        let idx = line.find(prefix)?;
        let rest = &line[idx + prefix.len()..];
        let start = rest.find('(')?;
        let end = rest.rfind(')')?;
        if end > start {
            Some(&rest[start + 1..end])
        } else {
            None
        }
    }

    fn extract_quoted(s: &str) -> Option<String> {
        let start = s.find('"')?;
        let rest = &s[start + 1..];
        let end = rest.find('"')?;
        Some(rest[..end].replace("\\n", "\n"))
    }

    fn parse_statement(line: &str) -> Option<ScriptOp> {
        // Arduino pinMode(pin, OUTPUT | INPUT | INPUT_PULLUP)
        if let Some(args) = Self::extract_parens(line, "pinMode") {
            let pin = Self::parse_first_u8(args)? & 7;
            let upper = args.to_ascii_uppercase();
            let output = upper.contains("OUTPUT");
            let pullup = upper.contains("PULLUP");
            return Some(ScriptOp::PinDir { pin, output, pullup });
        }
        // ESP-IDF gpio_set_direction(pin, GPIO_MODE_OUTPUT | GPIO_MODE_INPUT)
        if let Some(args) = Self::extract_parens(line, "gpio_set_direction") {
            let pin = Self::parse_first_u8(args)? & 7;
            let output = args.to_ascii_uppercase().contains("OUTPUT");
            return Some(ScriptOp::PinDir {
                pin,
                output,
                pullup: false,
            });
        }
        // Arduino digitalWrite(pin, HIGH|LOW|1|0)
        if let Some(args) = Self::extract_parens(line, "digitalWrite") {
            let pin = Self::parse_first_u8(args)? & 7;
            let rhs = args.split(',').nth(1)?.trim().to_ascii_uppercase();
            let high = rhs == "HIGH" || rhs == "1" || rhs == "TRUE";
            return Some(ScriptOp::PinWrite { pin, high });
        }
        // ESP-IDF gpio_set_level(pin, 1|0)
        if let Some(args) = Self::extract_parens(line, "gpio_set_level") {
            let pin = Self::parse_first_u8(args)? & 7;
            let rhs = args.split(',').nth(1)?.trim();
            let high = rhs == "1" || rhs.eq_ignore_ascii_case("true");
            return Some(ScriptOp::PinWrite { pin, high });
        }
        // Arduino Serial.println("...") / Serial.print("...")
        if let Some(args) = Self::extract_parens(line, "Serial.println") {
            let mut txt = Self::extract_quoted(args).unwrap_or_else(|| args.trim().to_string());
            txt.push('\n');
            return Some(ScriptOp::SerialPrint { text: txt });
        }
        if let Some(args) = Self::extract_parens(line, "Serial.print") {
            let txt = Self::extract_quoted(args).unwrap_or_else(|| args.trim().to_string());
            return Some(ScriptOp::SerialPrint { text: txt });
        }
        // ESP-IDF ESP_LOGI("TAG", "MSG") / printf("...")
        if let Some(args) = Self::extract_parens(line, "ESP_LOGI") {
            let parts: Vec<&str> = args.splitn(2, ',').collect();
            let msg = parts
                .get(1)
                .and_then(|p| Self::extract_quoted(p))
                .or_else(|| Self::extract_quoted(args))
                .unwrap_or_else(|| "ESP-IDF".into());
            let mut txt = msg;
            if !txt.ends_with('\n') {
                txt.push('\n');
            }
            return Some(ScriptOp::SerialPrint { text: txt });
        }
        if let Some(args) = Self::extract_parens(line, "printf") {
            let txt = Self::extract_quoted(args).unwrap_or_else(|| args.trim().to_string());
            return Some(ScriptOp::SerialPrint { text: txt });
        }
        // delay(ms) / vTaskDelay(pdMS_TO_TICKS(ms))
        if let Some(args) = Self::extract_parens(line, "delay") {
            let digits: String = args.chars().filter(|c| c.is_ascii_digit()).collect();
            let ms = digits.parse::<u64>().unwrap_or(1).clamp(1, 50);
            return Some(ScriptOp::DelayTicks { ticks: ms * 4 });
        }
        if let Some(args) = Self::extract_parens(line, "vTaskDelay") {
            let digits: String = args.chars().filter(|c| c.is_ascii_digit()).collect();
            let ms = digits.parse::<u64>().unwrap_or(1).clamp(1, 50);
            return Some(ScriptOp::DelayTicks { ticks: ms * 4 });
        }
        None
    }

    pub fn step(&mut self) {
        self.ticks += 1;
        if self.wait_ticks > 0 {
            self.wait_ticks -= 1;
            return;
        }
        let op = if !self.in_loop {
            if self.op_idx < self.setup_ops.len() {
                let op = self.setup_ops[self.op_idx].clone();
                self.op_idx += 1;
                if self.op_idx >= self.setup_ops.len() {
                    self.in_loop = true;
                    self.op_idx = 0;
                }
                op
            } else {
                self.in_loop = true;
                self.op_idx = 0;
                return;
            }
        } else {
            if self.loop_ops.is_empty() {
                return;
            }
            let op = self.loop_ops[self.op_idx % self.loop_ops.len()].clone();
            self.op_idx = (self.op_idx + 1) % self.loop_ops.len();
            op
        };

        match op {
            ScriptOp::PinDir { pin, output, pullup } => {
                let mask = 1u8 << (pin & 7);
                if output {
                    self.ddr |= mask;
                } else {
                    self.ddr &= !mask;
                }
                if pullup {
                    self.pullup |= mask;
                } else {
                    self.pullup &= !mask;
                }
            }
            ScriptOp::PinWrite { pin, high } => {
                let mask = 1u8 << (pin & 7);
                if high {
                    self.port |= mask;
                } else {
                    self.port &= !mask;
                }
            }
            ScriptOp::PinToggle { pin } => {
                self.port ^= 1u8 << (pin & 7);
            }
            ScriptOp::SerialPrint { text } => {
                self.uart_tx.extend_from_slice(text.as_bytes());
            }
            ScriptOp::DelayTicks { ticks } => {
                self.wait_ticks = ticks;
            }
        }
    }
}

// ============================================================================
// 5. Unified Multi-Architecture MCU Wrapper
// ============================================================================

#[derive(Debug, Clone)]
pub enum MultiMcu {
    Avr8(McuCore),
    Arduino(ScriptMcuCore),
    ArmCortexM(ArmThumbCore),
    Pic14(Pic14Core),
    Esp32Rv32(Rv32Core),
    EspIdf(ScriptMcuCore),
}

impl MultiMcu {
    pub fn from_arch_and_input(
        arch: McuArch,
        input: Option<&str>,
        clock_hz: f64,
    ) -> Result<Self, String> {
        let payload = input
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| arch.default_program());
        match arch {
            McuArch::Avr8 => Ok(Self::Avr8(McuCore::from_intel_hex(payload, clock_hz)?)),
            McuArch::Arduino => Ok(Self::Arduino(ScriptMcuCore::from_source(
                McuArch::Arduino,
                payload,
                clock_hz,
            )?)),
            McuArch::ArmCortexM => Ok(Self::ArmCortexM(ArmThumbCore::from_intel_hex(
                payload, clock_hz,
            )?)),
            McuArch::Pic14 => Ok(Self::Pic14(Pic14Core::from_intel_hex(payload, clock_hz)?)),
            McuArch::Esp32Rv32 => Ok(Self::Esp32Rv32(Rv32Core::from_intel_hex(
                payload, clock_hz,
            )?)),
            McuArch::EspIdf => Ok(Self::EspIdf(ScriptMcuCore::from_source(
                McuArch::EspIdf,
                payload,
                clock_hz,
            )?)),
        }
    }

    pub fn arch(&self) -> McuArch {
        match self {
            Self::Avr8(_) => McuArch::Avr8,
            Self::Arduino(_) => McuArch::Arduino,
            Self::ArmCortexM(_) => McuArch::ArmCortexM,
            Self::Pic14(_) => McuArch::Pic14,
            Self::Esp32Rv32(_) => McuArch::Esp32Rv32,
            Self::EspIdf(_) => McuArch::EspIdf,
        }
    }

    pub fn vdd(&self) -> f64 {
        self.arch().vdd()
    }

    pub fn clock_hz(&self) -> f64 {
        match self {
            Self::Avr8(c) => c.clock_hz,
            Self::Arduino(c) | Self::EspIdf(c) => c.clock_hz,
            Self::ArmCortexM(c) => c.clock_hz,
            Self::Pic14(c) => c.clock_hz,
            Self::Esp32Rv32(c) => c.clock_hz,
        }
    }

    pub fn ticks(&self) -> u64 {
        match self {
            Self::Avr8(c) => c.ticks,
            Self::Arduino(c) | Self::EspIdf(c) => c.ticks,
            Self::ArmCortexM(c) => c.ticks,
            Self::Pic14(c) => c.ticks,
            Self::Esp32Rv32(c) => c.ticks,
        }
    }

    pub fn step(&mut self) {
        match self {
            Self::Avr8(c) => c.step_instruction(),
            Self::Arduino(c) | Self::EspIdf(c) => c.step(),
            Self::ArmCortexM(c) => c.step(),
            Self::Pic14(c) => c.step(),
            Self::Esp32Rv32(c) => c.step(),
        }
    }

    pub fn gpio_dir(&self) -> u8 {
        match self {
            Self::Avr8(c) => c.ddr_b,
            Self::Arduino(c) | Self::EspIdf(c) => c.ddr,
            Self::ArmCortexM(c) => c.gpio_dir_mask(),
            Self::Pic14(c) => !c.ram[Pic14Core::TRISB],
            Self::Esp32Rv32(c) => (c.gpio_enable & 0xFF) as u8,
        }
    }

    pub fn gpio_out(&self) -> u8 {
        match self {
            Self::Avr8(c) => c.port_b,
            Self::Arduino(c) | Self::EspIdf(c) => c.port,
            Self::ArmCortexM(c) => (c.gpioa_odr & 0xFF) as u8,
            Self::Pic14(c) => c.ram[Pic14Core::PORTB],
            Self::Esp32Rv32(c) => (c.gpio_out & 0xFF) as u8,
        }
    }

    pub fn gpio_in(&self) -> u8 {
        match self {
            Self::Avr8(c) => c.pin_b_ext,
            Self::Arduino(c) | Self::EspIdf(c) => c.pin_in,
            Self::ArmCortexM(c) => c.gpioa_idr,
            Self::Pic14(c) => c.pin_b_ext,
            Self::Esp32Rv32(c) => c.gpio_in,
        }
    }

    pub fn set_external_pin(&mut self, bit: u8, high: bool) {
        let mask = 1u8 << (bit & 7);
        let reg = match self {
            Self::Avr8(c) => &mut c.pin_b_ext,
            Self::Arduino(c) | Self::EspIdf(c) => &mut c.pin_in,
            Self::ArmCortexM(c) => &mut c.gpioa_idr,
            Self::Pic14(c) => &mut c.pin_b_ext,
            Self::Esp32Rv32(c) => &mut c.gpio_in,
        };
        if high {
            *reg |= mask;
        } else {
            *reg &= !mask;
        }
    }

    pub fn set_external_port(&mut self, val: u8) {
        match self {
            Self::Avr8(c) => c.pin_b_ext = val,
            Self::Arduino(c) | Self::EspIdf(c) => c.pin_in = val,
            Self::ArmCortexM(c) => c.gpioa_idr = val,
            Self::Pic14(c) => c.pin_b_ext = val,
            Self::Esp32Rv32(c) => c.gpio_in = val,
        }
    }

    pub fn pin_drive(&self, bit: u8) -> (f64, f64) {
        let mask = 1u8 << (bit & 7);
        match self {
            Self::Avr8(c) => c.pin_drive(bit),
            Self::Arduino(c) | Self::EspIdf(c) => norton_pin_drive(
                c.vdd,
                (c.ddr & mask) != 0,
                (c.port & mask) != 0,
                (c.pullup & mask) != 0,
            ),
            Self::ArmCortexM(c) => norton_pin_drive(
                c.vdd,
                (c.gpio_dir_mask() & mask) != 0,
                ((c.gpioa_odr as u8) & mask) != 0,
                false,
            ),
            Self::Pic14(c) => norton_pin_drive(
                c.vdd,
                (c.ram[Pic14Core::TRISB] & mask) == 0,
                (c.ram[Pic14Core::PORTB] & mask) != 0,
                false,
            ),
            Self::Esp32Rv32(c) => norton_pin_drive(
                c.vdd,
                ((c.gpio_enable as u8) & mask) != 0,
                ((c.gpio_out as u8) & mask) != 0,
                false,
            ),
        }
    }

    pub fn sample_analog_pin(&mut self, bit: u8, v_analog: f64) {
        let vdd = self.vdd();
        match self {
            Self::Avr8(c) => c.sample_analog_pin(bit, v_analog),
            Self::Arduino(c) | Self::EspIdf(c) => schmitt_update(&mut c.pin_in, bit, vdd, v_analog),
            Self::ArmCortexM(c) => schmitt_update(&mut c.gpioa_idr, bit, vdd, v_analog),
            Self::Pic14(c) => schmitt_update(&mut c.pin_b_ext, bit, vdd, v_analog),
            Self::Esp32Rv32(c) => schmitt_update(&mut c.gpio_in, bit, vdd, v_analog),
        }
    }

    pub fn uart_bytes(&self) -> &[u8] {
        match self {
            Self::Avr8(c) => &c.uart_tx,
            Self::Arduino(c) | Self::EspIdf(c) => &c.uart_tx,
            Self::ArmCortexM(c) => &c.uart_tx,
            Self::Pic14(c) => &c.uart_tx,
            Self::Esp32Rv32(c) => &c.uart_tx,
        }
    }

    pub fn uart_string(&self) -> String {
        String::from_utf8_lossy(self.uart_bytes()).into_owned()
    }


    /// Side-effect-free live register read for the Animated Register Configurator & MCP tools.
    pub fn peek_register(&self, addr: u32) -> u32 {
        let arch = self.arch();
        let default_reset = crate::registers::registers_for_arch(arch)
            .iter()
            .find(|r| r.addr == addr)
            .map(|r| r.reset_value)
            .unwrap_or(0);
        match self {
            Self::ArmCortexM(c) => match addr {
                ArmThumbCore::GPIOA_MODER => c.gpioa_moder,
                ArmThumbCore::GPIOA_IDR => c.gpioa_idr as u32,
                ArmThumbCore::GPIOA_ODR => c.gpioa_odr,
                ArmThumbCore::USART1_DR => c.uart_tx.last().copied().unwrap_or(0) as u32,
                _ => c.shadow_regs.get(&addr).copied().unwrap_or(default_reset),
            },
            Self::Avr8(c) => match addr {
                0x23 => (c.port_b & c.ddr_b) as u32 | (c.pin_b_ext & !c.ddr_b) as u32,
                0x24 => c.ddr_b as u32,
                0x25 => c.port_b as u32,
                _ => c.shadow_regs.get(&addr).copied().unwrap_or(default_reset),
            },
            Self::Arduino(c) => match addr {
                0x23 => (c.port & c.ddr) as u32 | (c.pin_in & !c.ddr) as u32,
                0x24 => c.ddr as u32,
                0x25 => c.port as u32,
                _ => c.shadow_regs.get(&addr).copied().unwrap_or(default_reset),
            },
            Self::Pic14(c) => {
                if (addr as usize) < c.ram.len() {
                    match addr {
                        0x03 => c.ram[Pic14Core::STATUS] as u32,
                        0x06 => {
                            let tris = c.ram[Pic14Core::TRISB];
                            ((c.ram[Pic14Core::PORTB] & !tris) | (c.pin_b_ext & tris)) as u32
                        }
                        0x86 => c.ram[Pic14Core::TRISB] as u32,
                        0x19 => c.uart_tx.last().copied().unwrap_or(0) as u32,
                        _ => c
                            .shadow_regs
                            .get(&addr)
                            .copied()
                            .unwrap_or(default_reset),
                    }
                } else {
                    c.shadow_regs.get(&addr).copied().unwrap_or(default_reset)
                }
            }
            Self::Esp32Rv32(c) => match addr {
                Rv32Core::GPIO_OUT_REG => c.gpio_out,
                Rv32Core::GPIO_ENABLE_REG => c.gpio_enable,
                Rv32Core::GPIO_IN_REG => c.gpio_in as u32,
                Rv32Core::UART0_FIFO_REG => c.uart_tx.last().copied().unwrap_or(0) as u32,
                _ => c.shadow_regs.get(&addr).copied().unwrap_or(default_reset),
            },
            Self::EspIdf(c) => match addr {
                0x6000_4004 => c.port as u32,
                0x6000_4020 => c.ddr as u32,
                0x6000_403C => c.pin_in as u32,
                0x6000_0000 => c.uart_tx.last().copied().unwrap_or(0) as u32,
                _ => c.shadow_regs.get(&addr).copied().unwrap_or(default_reset),
            },
        }
    }

    /// Bidirectional live register write: immediately updates MCU GPIO/UART peripherals & 3D pins.
    pub fn write_register(&mut self, addr: u32, val: u32) {
        match self {
            Self::ArmCortexM(c) => match addr {
                ArmThumbCore::GPIOA_MODER => c.gpioa_moder = val,
                ArmThumbCore::GPIOA_ODR => c.gpioa_odr = val & 0xFFFF,
                ArmThumbCore::GPIOA_IDR => {} // Read-only input data register
                ArmThumbCore::USART1_DR => c.uart_tx.push((val & 0xFF) as u8),
                _ => {
                    c.shadow_regs.insert(addr, val);
                }
            },
            Self::Avr8(c) => match addr {
                0x23 => c.port_b ^= (val & 0xFF) as u8, // ATmega328P PINB write-1 toggles PORTB
                0x24 => c.ddr_b = (val & 0xFF) as u8,
                0x25 => c.port_b = (val & 0xFF) as u8,
                _ => {
                    c.shadow_regs.insert(addr, val & 0xFF);
                }
            },
            Self::Arduino(c) => match addr {
                0x23 => c.port ^= (val & 0xFF) as u8,
                0x24 => c.ddr = (val & 0xFF) as u8,
                0x25 => c.port = (val & 0xFF) as u8,
                _ => {
                    c.shadow_regs.insert(addr, val & 0xFF);
                }
            },
            Self::Pic14(c) => match addr {
                0x03 => c.ram[Pic14Core::STATUS] = (val & 0xFF) as u8,
                0x06 => c.ram[Pic14Core::PORTB] = (val & 0xFF) as u8,
                0x86 => c.ram[Pic14Core::TRISB] = (val & 0xFF) as u8,
                0x19 => c.uart_tx.push((val & 0xFF) as u8),
                _ => {
                    c.shadow_regs.insert(addr, val & 0xFF);
                }
            },
            Self::Esp32Rv32(c) => match addr {
                Rv32Core::GPIO_OUT_REG => c.gpio_out = val,
                Rv32Core::GPIO_ENABLE_REG => c.gpio_enable = val,
                Rv32Core::GPIO_IN_REG => {} // Read-only
                Rv32Core::UART0_FIFO_REG => c.uart_tx.push((val & 0xFF) as u8),
                _ => {
                    c.shadow_regs.insert(addr, val);
                }
            },
            Self::EspIdf(c) => match addr {
                0x6000_4004 => c.port = (val & 0xFF) as u8,
                0x6000_4020 => c.ddr = (val & 0xFF) as u8,
                0x6000_403C => {} // Read-only
                0x6000_0000 => c.uart_tx.push((val & 0xFF) as u8),
                _ => {
                    c.shadow_regs.insert(addr, val);
                }
            },
        }
    }

    pub fn run_standalone(&mut self, cycles: usize, sample_every: usize) -> McuSimResult {
        let sample_every = sample_every.max(1);
        let mut samples = Vec::new();
        for c in 0..cycles {
            self.step();
            if c % sample_every == 0 {
                let dir = self.gpio_dir();
                let out = self.gpio_out();
                let inp = self.gpio_in();
                samples.push(McuTraceSample {
                    tick: self.ticks(),
                    time_s: self.ticks() as f64 / self.clock_hz(),
                    port_b: out,
                    pin_b: (out & dir) | (inp & !dir),
                });
            }
        }
        McuSimResult {
            clock_hz: self.clock_hz(),
            total_ticks: self.ticks(),
            uart_output: self.uart_string(),
            samples,
        }
    }
}
