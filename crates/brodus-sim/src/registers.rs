//! Datasheet-verified hardware register maps, bit-field definitions, and C code generator
//! for the Brodus Animated Register Configuration Panel & MCP tools.
//!
//! Covers all 4 hardware register families supported by `MultiMcu`:
//! - ARM Cortex-M (STM32F4 32-bit)
//! - AVR8 / Arduino (ATmega328P 8-bit)
//! - PIC14 (PIC16F877A 8-bit)
//! - ESP32-C3 / ESP-IDF (RISC-V 32-bit)

use crate::mcu_multi::McuArch;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegCategory {
    Gpio,
    ClockRcc,
    Uart,
    TimerSysTick,
}

impl RegCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::Gpio => "GPIO",
            Self::ClockRcc => "RCC / Clock",
            Self::Uart => "UART",
            Self::TimerSysTick => "Timer / SysTick",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessMode {
    Rw,
    Ro,
    Wo,
    /// Read / Clear by writing 0 (e.g., STM32 USART_SR)
    RcW0,
    /// Write 1 to Clear (e.g., AVR UCSR0A.TXC0)
    W1C,
    /// Toggle-on-Write-1 (e.g., AVR PINB)
    T1W,
}

impl AccessMode {
    pub fn is_writable(self) -> bool {
        !matches!(self, Self::Ro)
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Rw => "RW",
            Self::Ro => "RO",
            Self::Wo => "WO",
            Self::RcW0 => "rc_w0",
            Self::W1C => "W1C",
            Self::T1W => "T1W",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct BitEnumOption {
    pub value: u32,
    pub label: &'static str,
    pub description: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct BitFieldDef {
    pub name: &'static str,
    pub bit_low: u8,
    pub bit_high: u8,
    pub access: AccessMode,
    pub description: &'static str,
    pub color_rgb: [u8; 3],
    pub enums: &'static [BitEnumOption],
}

impl BitFieldDef {
    pub fn width(&self) -> u8 {
        self.bit_high.saturating_sub(self.bit_low) + 1
    }

    pub fn mask(&self) -> u32 {
        let w = self.width();
        if w >= 32 {
            u32::MAX
        } else {
            ((1u32 << w) - 1) << self.bit_low
        }
    }

    pub fn extract(&self, reg_val: u32) -> u32 {
        (reg_val & self.mask()) >> self.bit_low
    }

    pub fn insert(&self, reg_val: u32, field_val: u32) -> u32 {
        (reg_val & !self.mask()) | ((field_val << self.bit_low) & self.mask())
    }

    pub fn decode_label(&self, reg_val: u32) -> Option<&'static str> {
        let v = self.extract(reg_val);
        self.enums.iter().find(|e| e.value == v).map(|e| e.label)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RegisterDef {
    pub name: &'static str,
    pub addr: u32,
    pub alt_addr_label: Option<&'static str>,
    pub width_bits: u8,
    pub reset_value: u32,
    pub category: RegCategory,
    pub description: &'static str,
    pub fields: &'static [BitFieldDef],
}

impl RegisterDef {
    pub fn field_for_bit(&self, bit: u8) -> Option<&BitFieldDef> {
        self.fields
            .iter()
            .find(|f| bit >= f.bit_low && bit <= f.bit_high)
    }

    pub fn value_mask(&self) -> u32 {
        if self.width_bits >= 32 {
            u32::MAX
        } else {
            (1u32 << self.width_bits) - 1
        }
    }
}

// ============================================================================
// Common Enum Tables
// ============================================================================

const EN_DIS: &[BitEnumOption] = &[
    BitEnumOption { value: 0, label: "Disabled", description: "Feature disabled" },
    BitEnumOption { value: 1, label: "Enabled", description: "Feature enabled" },
];

const ARM_MODER_ENUM: &[BitEnumOption] = &[
    BitEnumOption { value: 0, label: "00: Input", description: "Input (reset state)" },
    BitEnumOption { value: 1, label: "01: Output", description: "General purpose push-pull/open-drain output" },
    BitEnumOption { value: 2, label: "10: AltFunc", description: "Alternate function peripheral mode" },
    BitEnumOption { value: 3, label: "11: Analog", description: "Analog ADC/DAC mode" },
];

const ARM_OSPEED_ENUM: &[BitEnumOption] = &[
    BitEnumOption { value: 0, label: "00: Low (2 MHz)", description: "Low slew rate" },
    BitEnumOption { value: 1, label: "01: Med (25 MHz)", description: "Medium slew rate" },
    BitEnumOption { value: 2, label: "10: High (50 MHz)", description: "High slew rate" },
    BitEnumOption { value: 3, label: "11: VHigh (100 MHz)", description: "Very high slew rate" },
];

const ARM_PUPD_ENUM: &[BitEnumOption] = &[
    BitEnumOption { value: 0, label: "00: None", description: "No pull-up, no pull-down" },
    BitEnumOption { value: 1, label: "01: Pull-Up", description: "Internal pull-up enabled" },
    BitEnumOption { value: 2, label: "10: Pull-Down", description: "Internal pull-down enabled" },
    BitEnumOption { value: 3, label: "11: Reserved", description: "Reserved" },
];

const ARM_OTYPE_ENUM: &[BitEnumOption] = &[
    BitEnumOption { value: 0, label: "0: Push-Pull", description: "Output push-pull (reset state)" },
    BitEnumOption { value: 1, label: "1: Open-Drain", description: "Output open-drain" },
];

const ARM_SYST_CLK_ENUM: &[BitEnumOption] = &[
    BitEnumOption { value: 0, label: "0: AHB/8", description: "External reference clock (AHB/8)" },
    BitEnumOption { value: 1, label: "1: CPU Clock", description: "Processor clock (AHB)" },
];

const ARM_TIM_CKD_ENUM: &[BitEnumOption] = &[
    BitEnumOption { value: 0, label: "00: 1x", description: "tDTS = tCK_INT" },
    BitEnumOption { value: 1, label: "01: 2x", description: "tDTS = 2 * tCK_INT" },
    BitEnumOption { value: 2, label: "10: 4x", description: "tDTS = 4 * tCK_INT" },
];

const AVR_DIR_ENUM: &[BitEnumOption] = &[
    BitEnumOption { value: 0, label: "0: Input", description: "Pin configured as High-Z input" },
    BitEnumOption { value: 1, label: "1: Output", description: "Pin configured as active output" },
];

const AVR_WGM0_ENUM: &[BitEnumOption] = &[
    BitEnumOption { value: 0, label: "00: Normal", description: "Normal timer mode" },
    BitEnumOption { value: 1, label: "01: Phase PWM", description: "PWM, Phase Correct" },
    BitEnumOption { value: 2, label: "10: CTC", description: "Clear Timer on Compare Match" },
    BitEnumOption { value: 3, label: "11: Fast PWM", description: "Fast PWM mode" },
];

const AVR_REFS_ENUM: &[BitEnumOption] = &[
    BitEnumOption { value: 0, label: "00: AREF", description: "External AREF pin" },
    BitEnumOption { value: 1, label: "01: AVCC", description: "AVCC with external cap at AREF" },
    BitEnumOption { value: 3, label: "11: Int 1.1V", description: "Internal 1.1V bandgap reference" },
];

const PIC_TRIS_ENUM: &[BitEnumOption] = &[
    BitEnumOption { value: 0, label: "0: Output", description: "PIC output driver enabled (0 = Output)" },
    BitEnumOption { value: 1, label: "1: Input", description: "PIC tri-state input (1 = Input)" },
];

const PIC_BANK_ENUM: &[BitEnumOption] = &[
    BitEnumOption { value: 0, label: "00: Bank 0", description: "Data memory Bank 0 (0x00-0x7F)" },
    BitEnumOption { value: 1, label: "01: Bank 1", description: "Data memory Bank 1 (0x80-0xFF)" },
    BitEnumOption { value: 2, label: "10: Bank 2", description: "Data memory Bank 2 (0x100-0x17F)" },
    BitEnumOption { value: 3, label: "11: Bank 3", description: "Data memory Bank 3 (0x180-0x1FF)" },
];

const PIC_PS_ENUM: &[BitEnumOption] = &[
    BitEnumOption { value: 0, label: "000: 1:2", description: "TMR0 prescaler 1:2 (WDT 1:1)" },
    BitEnumOption { value: 1, label: "001: 1:4", description: "TMR0 prescaler 1:4 (WDT 1:2)" },
    BitEnumOption { value: 2, label: "010: 1:8", description: "TMR0 prescaler 1:8 (WDT 1:4)" },
    BitEnumOption { value: 3, label: "011: 1:16", description: "TMR0 prescaler 1:16 (WDT 1:8)" },
    BitEnumOption { value: 4, label: "100: 1:32", description: "TMR0 prescaler 1:32 (WDT 1:16)" },
    BitEnumOption { value: 5, label: "101: 1:64", description: "TMR0 prescaler 1:64 (WDT 1:32)" },
    BitEnumOption { value: 6, label: "110: 1:128", description: "TMR0 prescaler 1:128 (WDT 1:64)" },
    BitEnumOption { value: 7, label: "111: 1:256", description: "TMR0 prescaler 1:256 (WDT 1:128)" },
];

const ESP_UART_BITS_ENUM: &[BitEnumOption] = &[
    BitEnumOption { value: 0, label: "00: 5-bit", description: "5 data bits" },
    BitEnumOption { value: 1, label: "01: 6-bit", description: "6 data bits" },
    BitEnumOption { value: 2, label: "10: 7-bit", description: "7 data bits" },
    BitEnumOption { value: 3, label: "11: 8-bit", description: "8 data bits (default)" },
];

const ESP_UART_STOP_ENUM: &[BitEnumOption] = &[
    BitEnumOption { value: 1, label: "01: 1 stop", description: "1 stop bit (default)" },
    BitEnumOption { value: 2, label: "10: 1.5 stop", description: "1.5 stop bits" },
    BitEnumOption { value: 3, label: "11: 2 stop", description: "2 stop bits" },
];

// ============================================================================
// ARM Cortex-M4 (STM32F4) Register Definitions
// ============================================================================

const ARM_RCC_AHB1ENR_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "GPIOAEN", bit_low: 0, bit_high: 0, access: AccessMode::Rw, description: "IO port A clock enable", color_rgb: [34, 197, 94], enums: EN_DIS },
    BitFieldDef { name: "GPIOBEN", bit_low: 1, bit_high: 1, access: AccessMode::Rw, description: "IO port B clock enable", color_rgb: [59, 130, 246], enums: EN_DIS },
    BitFieldDef { name: "GPIOCEN", bit_low: 2, bit_high: 2, access: AccessMode::Rw, description: "IO port C clock enable", color_rgb: [99, 102, 241], enums: EN_DIS },
    BitFieldDef { name: "GPIODEN", bit_low: 3, bit_high: 3, access: AccessMode::Rw, description: "IO port D clock enable", color_rgb: [168, 85, 247], enums: EN_DIS },
    BitFieldDef { name: "CRCEN", bit_low: 12, bit_high: 12, access: AccessMode::Rw, description: "CRC clock enable", color_rgb: [234, 179, 8], enums: EN_DIS },
    BitFieldDef { name: "CCMDATARAMEN", bit_low: 20, bit_high: 20, access: AccessMode::Rw, description: "CCM data RAM clock enable", color_rgb: [20, 184, 166], enums: EN_DIS },
    BitFieldDef { name: "DMA1EN", bit_low: 21, bit_high: 21, access: AccessMode::Rw, description: "DMA1 clock enable", color_rgb: [249, 115, 22], enums: EN_DIS },
    BitFieldDef { name: "DMA2EN", bit_low: 22, bit_high: 22, access: AccessMode::Rw, description: "DMA2 clock enable", color_rgb: [239, 68, 68], enums: EN_DIS },
];

const ARM_GPIOA_MODER_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "MODER0", bit_low: 0, bit_high: 1, access: AccessMode::Rw, description: "PA0 mode (LED1 output on live 3D board)", color_rgb: [34, 197, 94], enums: ARM_MODER_ENUM },
    BitFieldDef { name: "MODER1", bit_low: 2, bit_high: 3, access: AccessMode::Rw, description: "PA1 mode (Push-Button SW1 input)", color_rgb: [59, 130, 246], enums: ARM_MODER_ENUM },
    BitFieldDef { name: "MODER2", bit_low: 4, bit_high: 5, access: AccessMode::Rw, description: "PA2 mode", color_rgb: [99, 102, 241], enums: ARM_MODER_ENUM },
    BitFieldDef { name: "MODER3", bit_low: 6, bit_high: 7, access: AccessMode::Rw, description: "PA3 mode", color_rgb: [168, 85, 247], enums: ARM_MODER_ENUM },
    BitFieldDef { name: "MODER4", bit_low: 8, bit_high: 9, access: AccessMode::Rw, description: "PA4 mode", color_rgb: [236, 72, 153], enums: ARM_MODER_ENUM },
    BitFieldDef { name: "MODER5", bit_low: 10, bit_high: 11, access: AccessMode::Rw, description: "PA5 mode (Nucleo LD2)", color_rgb: [249, 115, 22], enums: ARM_MODER_ENUM },
    BitFieldDef { name: "MODER6", bit_low: 12, bit_high: 13, access: AccessMode::Rw, description: "PA6 mode", color_rgb: [234, 179, 8], enums: ARM_MODER_ENUM },
    BitFieldDef { name: "MODER7", bit_low: 14, bit_high: 15, access: AccessMode::Rw, description: "PA7 mode", color_rgb: [20, 184, 166], enums: ARM_MODER_ENUM },
    BitFieldDef { name: "MODER13", bit_low: 26, bit_high: 27, access: AccessMode::Rw, description: "PA13 mode (SWDIO reset=AF)", color_rgb: [148, 163, 184], enums: ARM_MODER_ENUM },
    BitFieldDef { name: "MODER14", bit_low: 28, bit_high: 29, access: AccessMode::Rw, description: "PA14 mode (SWCLK reset=AF)", color_rgb: [148, 163, 184], enums: ARM_MODER_ENUM },
    BitFieldDef { name: "MODER15", bit_low: 30, bit_high: 31, access: AccessMode::Rw, description: "PA15 mode (JTDI reset=AF)", color_rgb: [148, 163, 184], enums: ARM_MODER_ENUM },
];

const ARM_GPIOA_OTYPER_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "OT0", bit_low: 0, bit_high: 0, access: AccessMode::Rw, description: "PA0 output type", color_rgb: [34, 197, 94], enums: ARM_OTYPE_ENUM },
    BitFieldDef { name: "OT1", bit_low: 1, bit_high: 1, access: AccessMode::Rw, description: "PA1 output type", color_rgb: [59, 130, 246], enums: ARM_OTYPE_ENUM },
    BitFieldDef { name: "OT2", bit_low: 2, bit_high: 2, access: AccessMode::Rw, description: "PA2 output type", color_rgb: [99, 102, 241], enums: ARM_OTYPE_ENUM },
    BitFieldDef { name: "OT3", bit_low: 3, bit_high: 3, access: AccessMode::Rw, description: "PA3 output type", color_rgb: [168, 85, 247], enums: ARM_OTYPE_ENUM },
    BitFieldDef { name: "OT4..15", bit_low: 4, bit_high: 15, access: AccessMode::Rw, description: "PA4..PA15 output types", color_rgb: [100, 116, 139], enums: &[] },
];

const ARM_GPIOA_OSPEEDR_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "OSPEEDR0", bit_low: 0, bit_high: 1, access: AccessMode::Rw, description: "PA0 output speed", color_rgb: [34, 197, 94], enums: ARM_OSPEED_ENUM },
    BitFieldDef { name: "OSPEEDR1", bit_low: 2, bit_high: 3, access: AccessMode::Rw, description: "PA1 output speed", color_rgb: [59, 130, 246], enums: ARM_OSPEED_ENUM },
    BitFieldDef { name: "OSPEEDR2", bit_low: 4, bit_high: 5, access: AccessMode::Rw, description: "PA2 output speed", color_rgb: [99, 102, 241], enums: ARM_OSPEED_ENUM },
    BitFieldDef { name: "OSPEEDR3", bit_low: 6, bit_high: 7, access: AccessMode::Rw, description: "PA3 output speed", color_rgb: [168, 85, 247], enums: ARM_OSPEED_ENUM },
];

const ARM_GPIOA_PUPDR_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "PUPDR0", bit_low: 0, bit_high: 1, access: AccessMode::Rw, description: "PA0 pull-up/pull-down", color_rgb: [34, 197, 94], enums: ARM_PUPD_ENUM },
    BitFieldDef { name: "PUPDR1", bit_low: 2, bit_high: 3, access: AccessMode::Rw, description: "PA1 pull-up/pull-down", color_rgb: [59, 130, 246], enums: ARM_PUPD_ENUM },
    BitFieldDef { name: "PUPDR2", bit_low: 4, bit_high: 5, access: AccessMode::Rw, description: "PA2 pull-up/pull-down", color_rgb: [99, 102, 241], enums: ARM_PUPD_ENUM },
    BitFieldDef { name: "PUPDR3", bit_low: 6, bit_high: 7, access: AccessMode::Rw, description: "PA3 pull-up/pull-down", color_rgb: [168, 85, 247], enums: ARM_PUPD_ENUM },
];

const ARM_GPIOA_IDR_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "IDR0", bit_low: 0, bit_high: 0, access: AccessMode::Ro, description: "PA0 sampled input level", color_rgb: [34, 197, 94], enums: &[] },
    BitFieldDef { name: "IDR1", bit_low: 1, bit_high: 1, access: AccessMode::Ro, description: "PA1 sampled input level (SW1)", color_rgb: [59, 130, 246], enums: &[] },
    BitFieldDef { name: "IDR2..15", bit_low: 2, bit_high: 15, access: AccessMode::Ro, description: "PA2..PA15 sampled input levels", color_rgb: [100, 116, 139], enums: &[] },
];

const ARM_GPIOA_ODR_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "ODR0", bit_low: 0, bit_high: 0, access: AccessMode::Rw, description: "PA0 output latch (drives 3D LED1!)", color_rgb: [34, 197, 94], enums: &[] },
    BitFieldDef { name: "ODR1", bit_low: 1, bit_high: 1, access: AccessMode::Rw, description: "PA1 output latch", color_rgb: [59, 130, 246], enums: &[] },
    BitFieldDef { name: "ODR2", bit_low: 2, bit_high: 2, access: AccessMode::Rw, description: "PA2 output latch", color_rgb: [99, 102, 241], enums: &[] },
    BitFieldDef { name: "ODR3", bit_low: 3, bit_high: 3, access: AccessMode::Rw, description: "PA3 output latch", color_rgb: [168, 85, 247], enums: &[] },
    BitFieldDef { name: "ODR4..15", bit_low: 4, bit_high: 15, access: AccessMode::Rw, description: "PA4..PA15 output latches", color_rgb: [100, 116, 139], enums: &[] },
];

const ARM_USART1_SR_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "PE", bit_low: 0, bit_high: 0, access: AccessMode::Ro, description: "Parity error", color_rgb: [239, 68, 68], enums: &[] },
    BitFieldDef { name: "FE", bit_low: 1, bit_high: 1, access: AccessMode::Ro, description: "Framing error", color_rgb: [239, 68, 68], enums: &[] },
    BitFieldDef { name: "RXNE", bit_low: 5, bit_high: 5, access: AccessMode::RcW0, description: "Read data register not empty", color_rgb: [59, 130, 246], enums: &[] },
    BitFieldDef { name: "TC", bit_low: 6, bit_high: 6, access: AccessMode::RcW0, description: "Transmission complete", color_rgb: [34, 197, 94], enums: &[] },
    BitFieldDef { name: "TXE", bit_low: 7, bit_high: 7, access: AccessMode::Ro, description: "Transmit data register empty", color_rgb: [20, 184, 166], enums: &[] },
];

const ARM_USART1_DR_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "DR[8:0]", bit_low: 0, bit_high: 8, access: AccessMode::Rw, description: "Transmit/Receive data value (writing emits UART byte)", color_rgb: [249, 115, 22], enums: &[] },
];

const ARM_USART1_BRR_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "DIV_Fraction", bit_low: 0, bit_high: 3, access: AccessMode::Rw, description: "Fraction of USARTDIV", color_rgb: [59, 130, 246], enums: &[] },
    BitFieldDef { name: "DIV_Mantissa", bit_low: 4, bit_high: 15, access: AccessMode::Rw, description: "Mantissa of USARTDIV", color_rgb: [34, 197, 94], enums: &[] },
];

const ARM_USART1_CR1_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "RE", bit_low: 2, bit_high: 2, access: AccessMode::Rw, description: "Receiver enable", color_rgb: [59, 130, 246], enums: EN_DIS },
    BitFieldDef { name: "TE", bit_low: 3, bit_high: 3, access: AccessMode::Rw, description: "Transmitter enable", color_rgb: [34, 197, 94], enums: EN_DIS },
    BitFieldDef { name: "RXNEIE", bit_low: 5, bit_high: 5, access: AccessMode::Rw, description: "RXNE interrupt enable", color_rgb: [168, 85, 247], enums: EN_DIS },
    BitFieldDef { name: "PCE", bit_low: 10, bit_high: 10, access: AccessMode::Rw, description: "Parity control enable", color_rgb: [234, 179, 8], enums: EN_DIS },
    BitFieldDef { name: "UE", bit_low: 13, bit_high: 13, access: AccessMode::Rw, description: "USART global enable", color_rgb: [20, 184, 166], enums: EN_DIS },
    BitFieldDef { name: "OVER8", bit_low: 15, bit_high: 15, access: AccessMode::Rw, description: "Oversampling mode (0=16x, 1=8x)", color_rgb: [249, 115, 22], enums: &[] },
];

const ARM_SYST_CSR_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "ENABLE", bit_low: 0, bit_high: 0, access: AccessMode::Rw, description: "SysTick counter enable", color_rgb: [34, 197, 94], enums: EN_DIS },
    BitFieldDef { name: "TICKINT", bit_low: 1, bit_high: 1, access: AccessMode::Rw, description: "SysTick exception request enable", color_rgb: [59, 130, 246], enums: EN_DIS },
    BitFieldDef { name: "CLKSOURCE", bit_low: 2, bit_high: 2, access: AccessMode::Rw, description: "Clock source selection", color_rgb: [234, 179, 8], enums: ARM_SYST_CLK_ENUM },
    BitFieldDef { name: "COUNTFLAG", bit_low: 16, bit_high: 16, access: AccessMode::Ro, description: "Returns 1 if timer counted to 0 since last read", color_rgb: [249, 115, 22], enums: &[] },
];

const ARM_TIM2_CR1_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "CEN", bit_low: 0, bit_high: 0, access: AccessMode::Rw, description: "Counter enable", color_rgb: [34, 197, 94], enums: EN_DIS },
    BitFieldDef { name: "UDIS", bit_low: 1, bit_high: 1, access: AccessMode::Rw, description: "Update disable", color_rgb: [239, 68, 68], enums: EN_DIS },
    BitFieldDef { name: "OPM", bit_low: 3, bit_high: 3, access: AccessMode::Rw, description: "One-pulse mode", color_rgb: [168, 85, 247], enums: EN_DIS },
    BitFieldDef { name: "DIR", bit_low: 4, bit_high: 4, access: AccessMode::Rw, description: "Direction (0=Up, 1=Down)", color_rgb: [59, 130, 246], enums: &[] },
    BitFieldDef { name: "ARPE", bit_low: 7, bit_high: 7, access: AccessMode::Rw, description: "Auto-reload preload enable", color_rgb: [20, 184, 166], enums: EN_DIS },
    BitFieldDef { name: "CKD", bit_low: 8, bit_high: 9, access: AccessMode::Rw, description: "Clock division", color_rgb: [234, 179, 8], enums: ARM_TIM_CKD_ENUM },
];

pub const ARM_REGISTERS: &[RegisterDef] = &[
    RegisterDef { name: "RCC_AHB1ENR", addr: 0x4002_3830, alt_addr_label: None, width_bits: 32, reset_value: 0x0010_0000, category: RegCategory::ClockRcc, description: "RCC AHB1 peripheral clock enable register", fields: ARM_RCC_AHB1ENR_FIELDS },
    RegisterDef { name: "GPIOA_MODER", addr: 0x4002_0000, alt_addr_label: None, width_bits: 32, reset_value: 0xA800_0000, category: RegCategory::Gpio, description: "GPIO port A mode register (2 bits per pin)", fields: ARM_GPIOA_MODER_FIELDS },
    RegisterDef { name: "GPIOA_OTYPER", addr: 0x4002_0004, alt_addr_label: None, width_bits: 32, reset_value: 0x0000_0000, category: RegCategory::Gpio, description: "GPIO port A output type register (Push-Pull / Open-Drain)", fields: ARM_GPIOA_OTYPER_FIELDS },
    RegisterDef { name: "GPIOA_OSPEEDR", addr: 0x4002_0008, alt_addr_label: None, width_bits: 32, reset_value: 0x0C00_0000, category: RegCategory::Gpio, description: "GPIO port A output speed register", fields: ARM_GPIOA_OSPEEDR_FIELDS },
    RegisterDef { name: "GPIOA_PUPDR", addr: 0x4002_000C, alt_addr_label: None, width_bits: 32, reset_value: 0x6400_0000, category: RegCategory::Gpio, description: "GPIO port A pull-up/pull-down register", fields: ARM_GPIOA_PUPDR_FIELDS },
    RegisterDef { name: "GPIOA_IDR", addr: 0x4002_0010, alt_addr_label: None, width_bits: 32, reset_value: 0x0000_0000, category: RegCategory::Gpio, description: "GPIO port A input data register (live sampled pins)", fields: ARM_GPIOA_IDR_FIELDS },
    RegisterDef { name: "GPIOA_ODR", addr: 0x4002_0014, alt_addr_label: None, width_bits: 32, reset_value: 0x0000_0000, category: RegCategory::Gpio, description: "GPIO port A output data register (bit 0 drives LED1)", fields: ARM_GPIOA_ODR_FIELDS },
    RegisterDef { name: "USART1_SR", addr: 0x4001_1000, alt_addr_label: None, width_bits: 32, reset_value: 0x0000_00C0, category: RegCategory::Uart, description: "USART1 status register", fields: ARM_USART1_SR_FIELDS },
    RegisterDef { name: "USART1_DR", addr: 0x4001_1004, alt_addr_label: None, width_bits: 32, reset_value: 0x0000_0000, category: RegCategory::Uart, description: "USART1 data register (TX/RX)", fields: ARM_USART1_DR_FIELDS },
    RegisterDef { name: "USART1_BRR", addr: 0x4001_1008, alt_addr_label: None, width_bits: 32, reset_value: 0x0000_0000, category: RegCategory::Uart, description: "USART1 baud rate register", fields: ARM_USART1_BRR_FIELDS },
    RegisterDef { name: "USART1_CR1", addr: 0x4001_100C, alt_addr_label: None, width_bits: 32, reset_value: 0x0000_0000, category: RegCategory::Uart, description: "USART1 control register 1", fields: ARM_USART1_CR1_FIELDS },
    RegisterDef { name: "SYST_CSR", addr: 0xE000_E010, alt_addr_label: None, width_bits: 32, reset_value: 0x0000_0000, category: RegCategory::TimerSysTick, description: "ARM Cortex-M SysTick control & status register", fields: ARM_SYST_CSR_FIELDS },
    RegisterDef { name: "TIM2_CR1", addr: 0x4000_0000, alt_addr_label: None, width_bits: 32, reset_value: 0x0000_0000, category: RegCategory::TimerSysTick, description: "TIM2 control register 1", fields: ARM_TIM2_CR1_FIELDS },
];

// ============================================================================
// AVR8 / Arduino (ATmega328P) Register Definitions
// ============================================================================

const AVR_DDRB_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "DDB0", bit_low: 0, bit_high: 0, access: AccessMode::Rw, description: "PB0 direction (LED1 on Brodus 3D board)", color_rgb: [34, 197, 94], enums: AVR_DIR_ENUM },
    BitFieldDef { name: "DDB1", bit_low: 1, bit_high: 1, access: AccessMode::Rw, description: "PB1 direction (SW1 input)", color_rgb: [59, 130, 246], enums: AVR_DIR_ENUM },
    BitFieldDef { name: "DDB2..4", bit_low: 2, bit_high: 4, access: AccessMode::Rw, description: "PB2..PB4 direction", color_rgb: [99, 102, 241], enums: &[] },
    BitFieldDef { name: "DDB5", bit_low: 5, bit_high: 5, access: AccessMode::Rw, description: "PB5 direction (Arduino Uno D13 LED)", color_rgb: [249, 115, 22], enums: AVR_DIR_ENUM },
    BitFieldDef { name: "DDB6..7", bit_low: 6, bit_high: 7, access: AccessMode::Rw, description: "PB6..PB7 direction (XTAL)", color_rgb: [100, 116, 139], enums: &[] },
];

const AVR_PORTB_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "PB0", bit_low: 0, bit_high: 0, access: AccessMode::Rw, description: "PB0 output latch / pull-up (drives LED1!)", color_rgb: [34, 197, 94], enums: &[] },
    BitFieldDef { name: "PB1", bit_low: 1, bit_high: 1, access: AccessMode::Rw, description: "PB1 output latch / pull-up", color_rgb: [59, 130, 246], enums: &[] },
    BitFieldDef { name: "PB2..4", bit_low: 2, bit_high: 4, access: AccessMode::Rw, description: "PB2..PB4 output latch", color_rgb: [99, 102, 241], enums: &[] },
    BitFieldDef { name: "PB5", bit_low: 5, bit_high: 5, access: AccessMode::Rw, description: "PB5 output latch (Arduino D13)", color_rgb: [249, 115, 22], enums: &[] },
    BitFieldDef { name: "PB6..7", bit_low: 6, bit_high: 7, access: AccessMode::Rw, description: "PB6..PB7 output latch", color_rgb: [100, 116, 139], enums: &[] },
];

const AVR_PINB_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "PINB[7:0]", bit_low: 0, bit_high: 7, access: AccessMode::T1W, description: "Live Port B pin state (writing 1 toggles PORTB bit)", color_rgb: [20, 184, 166], enums: &[] },
];

const AVR_DDRD_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "DDD[7:0]", bit_low: 0, bit_high: 7, access: AccessMode::Rw, description: "Port D data direction (Arduino D0..D7)", color_rgb: [99, 102, 241], enums: &[] },
];

const AVR_PORTD_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "PD[7:0]", bit_low: 0, bit_high: 7, access: AccessMode::Rw, description: "Port D output latch / pull-up (Arduino D0..D7)", color_rgb: [168, 85, 247], enums: &[] },
];

const AVR_TCCR0A_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "WGM0", bit_low: 0, bit_high: 1, access: AccessMode::Rw, description: "Waveform Generation Mode", color_rgb: [34, 197, 94], enums: AVR_WGM0_ENUM },
    BitFieldDef { name: "COM0B", bit_low: 4, bit_high: 5, access: AccessMode::Rw, description: "Compare Match Output B Mode", color_rgb: [59, 130, 246], enums: &[] },
    BitFieldDef { name: "COM0A", bit_low: 6, bit_high: 7, access: AccessMode::Rw, description: "Compare Match Output A Mode", color_rgb: [249, 115, 22], enums: &[] },
];

const AVR_ADMUX_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "MUX", bit_low: 0, bit_high: 3, access: AccessMode::Rw, description: "Analog channel selection (ADC0..ADC7)", color_rgb: [34, 197, 94], enums: &[] },
    BitFieldDef { name: "ADLAR", bit_low: 5, bit_high: 5, access: AccessMode::Rw, description: "ADC left adjust result", color_rgb: [234, 179, 8], enums: EN_DIS },
    BitFieldDef { name: "REFS", bit_low: 6, bit_high: 7, access: AccessMode::Rw, description: "Voltage reference selection", color_rgb: [59, 130, 246], enums: AVR_REFS_ENUM },
];

const AVR_UCSR0A_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "U2X0", bit_low: 1, bit_high: 1, access: AccessMode::Rw, description: "Double USART transmission speed", color_rgb: [234, 179, 8], enums: EN_DIS },
    BitFieldDef { name: "UDRE0", bit_low: 5, bit_high: 5, access: AccessMode::Ro, description: "USART data register empty", color_rgb: [20, 184, 166], enums: &[] },
    BitFieldDef { name: "TXC0", bit_low: 6, bit_high: 6, access: AccessMode::W1C, description: "USART transmit complete (write 1 to clear)", color_rgb: [34, 197, 94], enums: &[] },
    BitFieldDef { name: "RXC0", bit_low: 7, bit_high: 7, access: AccessMode::Ro, description: "USART receive complete", color_rgb: [59, 130, 246], enums: &[] },
];

const AVR_UCSR0B_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "TXEN0", bit_low: 3, bit_high: 3, access: AccessMode::Rw, description: "Transmitter enable", color_rgb: [34, 197, 94], enums: EN_DIS },
    BitFieldDef { name: "RXEN0", bit_low: 4, bit_high: 4, access: AccessMode::Rw, description: "Receiver enable", color_rgb: [59, 130, 246], enums: EN_DIS },
    BitFieldDef { name: "RXCIE0", bit_low: 7, bit_high: 7, access: AccessMode::Rw, description: "RX complete interrupt enable", color_rgb: [168, 85, 247], enums: EN_DIS },
];

const AVR_UBRR0L_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "UBRR0L", bit_low: 0, bit_high: 7, access: AccessMode::Rw, description: "USART baud rate low byte (103 = 9600 bps @ 16 MHz)", color_rgb: [249, 115, 22], enums: &[] },
];

pub const AVR_REGISTERS: &[RegisterDef] = &[
    RegisterDef { name: "DDRB", addr: 0x24, alt_addr_label: Some("I/O 0x04"), width_bits: 8, reset_value: 0x00, category: RegCategory::Gpio, description: "Port B Data Direction Register (1=Output, 0=Input)", fields: AVR_DDRB_FIELDS },
    RegisterDef { name: "PORTB", addr: 0x25, alt_addr_label: Some("I/O 0x05"), width_bits: 8, reset_value: 0x00, category: RegCategory::Gpio, description: "Port B Data Register (bit 0 drives LED1)", fields: AVR_PORTB_FIELDS },
    RegisterDef { name: "PINB", addr: 0x23, alt_addr_label: Some("I/O 0x03"), width_bits: 8, reset_value: 0x00, category: RegCategory::Gpio, description: "Port B Input Pins (writing 1 toggles PORTB)", fields: AVR_PINB_FIELDS },
    RegisterDef { name: "DDRD", addr: 0x2A, alt_addr_label: Some("I/O 0x0A"), width_bits: 8, reset_value: 0x00, category: RegCategory::Gpio, description: "Port D Data Direction Register (D0..D7)", fields: AVR_DDRD_FIELDS },
    RegisterDef { name: "PORTD", addr: 0x2B, alt_addr_label: Some("I/O 0x0B"), width_bits: 8, reset_value: 0x00, category: RegCategory::Gpio, description: "Port D Data Register (D0..D7)", fields: AVR_PORTD_FIELDS },
    RegisterDef { name: "TCCR0A", addr: 0x44, alt_addr_label: Some("I/O 0x24"), width_bits: 8, reset_value: 0x00, category: RegCategory::TimerSysTick, description: "Timer/Counter 0 Control Register A", fields: AVR_TCCR0A_FIELDS },
    RegisterDef { name: "ADMUX", addr: 0x7C, alt_addr_label: Some("Ext I/O"), width_bits: 8, reset_value: 0x00, category: RegCategory::ClockRcc, description: "ADC Multiplexer Selection Register", fields: AVR_ADMUX_FIELDS },
    RegisterDef { name: "UCSR0A", addr: 0xC0, alt_addr_label: Some("Ext I/O"), width_bits: 8, reset_value: 0x20, category: RegCategory::Uart, description: "USART0 Control and Status Register A", fields: AVR_UCSR0A_FIELDS },
    RegisterDef { name: "UCSR0B", addr: 0xC1, alt_addr_label: Some("Ext I/O"), width_bits: 8, reset_value: 0x00, category: RegCategory::Uart, description: "USART0 Control and Status Register B", fields: AVR_UCSR0B_FIELDS },
    RegisterDef { name: "UBRR0L", addr: 0xC4, alt_addr_label: Some("Ext I/O"), width_bits: 8, reset_value: 0x00, category: RegCategory::Uart, description: "USART0 Baud Rate Register Low", fields: AVR_UBRR0L_FIELDS },
];

// ============================================================================
// PIC14 (PIC16F877A) Register Definitions
// ============================================================================

const PIC_STATUS_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "C", bit_low: 0, bit_high: 0, access: AccessMode::Rw, description: "Carry / Borrow flag", color_rgb: [34, 197, 94], enums: &[] },
    BitFieldDef { name: "DC", bit_low: 1, bit_high: 1, access: AccessMode::Rw, description: "Digit Carry flag", color_rgb: [59, 130, 246], enums: &[] },
    BitFieldDef { name: "Z", bit_low: 2, bit_high: 2, access: AccessMode::Rw, description: "Zero flag", color_rgb: [234, 179, 8], enums: &[] },
    BitFieldDef { name: "RP", bit_low: 5, bit_high: 6, access: AccessMode::Rw, description: "Register Bank Select bits", color_rgb: [168, 85, 247], enums: PIC_BANK_ENUM },
    BitFieldDef { name: "IRP", bit_low: 7, bit_high: 7, access: AccessMode::Rw, description: "Indirect Register Bank Select", color_rgb: [249, 115, 22], enums: &[] },
];

const PIC_PORTB_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "RB0", bit_low: 0, bit_high: 0, access: AccessMode::Rw, description: "RB0 pin (drives LED1 when TRISB.0=0)", color_rgb: [34, 197, 94], enums: &[] },
    BitFieldDef { name: "RB1", bit_low: 1, bit_high: 1, access: AccessMode::Rw, description: "RB1 pin (SW1 input)", color_rgb: [59, 130, 246], enums: &[] },
    BitFieldDef { name: "RB2..7", bit_low: 2, bit_high: 7, access: AccessMode::Rw, description: "RB2..RB7 pins", color_rgb: [100, 116, 139], enums: &[] },
];

const PIC_TRISB_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "TRISB0", bit_low: 0, bit_high: 0, access: AccessMode::Rw, description: "RB0 direction (0=Output, 1=Input)", color_rgb: [34, 197, 94], enums: PIC_TRIS_ENUM },
    BitFieldDef { name: "TRISB1", bit_low: 1, bit_high: 1, access: AccessMode::Rw, description: "RB1 direction (0=Output, 1=Input)", color_rgb: [59, 130, 246], enums: PIC_TRIS_ENUM },
    BitFieldDef { name: "TRISB2..7", bit_low: 2, bit_high: 7, access: AccessMode::Rw, description: "RB2..RB7 direction (0=Out, 1=In)", color_rgb: [100, 116, 139], enums: &[] },
];

const PIC_INTCON_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "RBIF", bit_low: 0, bit_high: 0, access: AccessMode::Rw, description: "RB port change interrupt flag", color_rgb: [59, 130, 246], enums: &[] },
    BitFieldDef { name: "TMR0IF", bit_low: 2, bit_high: 2, access: AccessMode::Rw, description: "TMR0 overflow interrupt flag", color_rgb: [234, 179, 8], enums: &[] },
    BitFieldDef { name: "TMR0IE", bit_low: 5, bit_high: 5, access: AccessMode::Rw, description: "TMR0 overflow interrupt enable", color_rgb: [20, 184, 166], enums: EN_DIS },
    BitFieldDef { name: "PEIE", bit_low: 6, bit_high: 6, access: AccessMode::Rw, description: "Peripheral interrupt enable", color_rgb: [168, 85, 247], enums: EN_DIS },
    BitFieldDef { name: "GIE", bit_low: 7, bit_high: 7, access: AccessMode::Rw, description: "Global interrupt enable", color_rgb: [34, 197, 94], enums: EN_DIS },
];

const PIC_OPTION_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "PS", bit_low: 0, bit_high: 2, access: AccessMode::Rw, description: "Prescaler rate select", color_rgb: [34, 197, 94], enums: PIC_PS_ENUM },
    BitFieldDef { name: "PSA", bit_low: 3, bit_high: 3, access: AccessMode::Rw, description: "Prescaler assignment (0=TMR0, 1=WDT)", color_rgb: [59, 130, 246], enums: &[] },
    BitFieldDef { name: "T0CS", bit_low: 5, bit_high: 5, access: AccessMode::Rw, description: "TMR0 clock source (0=Fosc/4, 1=RA4)", color_rgb: [234, 179, 8], enums: &[] },
    BitFieldDef { name: "nRBPU", bit_low: 7, bit_high: 7, access: AccessMode::Rw, description: "PORTB pull-up disable (0=Enabled)", color_rgb: [249, 115, 22], enums: &[] },
];

const PIC_TXSTA_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "TRMT", bit_low: 1, bit_high: 1, access: AccessMode::Ro, description: "Transmit shift register empty", color_rgb: [20, 184, 166], enums: &[] },
    BitFieldDef { name: "BRGH", bit_low: 2, bit_high: 2, access: AccessMode::Rw, description: "High baud rate select", color_rgb: [234, 179, 8], enums: EN_DIS },
    BitFieldDef { name: "SYNC", bit_low: 4, bit_high: 4, access: AccessMode::Rw, description: "USART mode (0=Async, 1=Sync)", color_rgb: [168, 85, 247], enums: &[] },
    BitFieldDef { name: "TXEN", bit_low: 5, bit_high: 5, access: AccessMode::Rw, description: "Transmit enable", color_rgb: [34, 197, 94], enums: EN_DIS },
];

const PIC_RCSTA_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "CREN", bit_low: 4, bit_high: 4, access: AccessMode::Rw, description: "Continuous receive enable", color_rgb: [59, 130, 246], enums: EN_DIS },
    BitFieldDef { name: "SPEN", bit_low: 7, bit_high: 7, access: AccessMode::Rw, description: "Serial port enable", color_rgb: [34, 197, 94], enums: EN_DIS },
];

const PIC_TXREG_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "TXREG", bit_low: 0, bit_high: 7, access: AccessMode::Rw, description: "USART transmit byte register", color_rgb: [249, 115, 22], enums: &[] },
];

pub const PIC_REGISTERS: &[RegisterDef] = &[
    RegisterDef { name: "STATUS", addr: 0x03, alt_addr_label: Some("All Banks"), width_bits: 8, reset_value: 0x18, category: RegCategory::ClockRcc, description: "PIC14 Core Status & Bank Select Register", fields: PIC_STATUS_FIELDS },
    RegisterDef { name: "TRISB", addr: 0x86, alt_addr_label: Some("Bank 1"), width_bits: 8, reset_value: 0xFF, category: RegCategory::Gpio, description: "PORTB Tri-State Control (0=Output, 1=Input)", fields: PIC_TRISB_FIELDS },
    RegisterDef { name: "PORTB", addr: 0x06, alt_addr_label: Some("Bank 0"), width_bits: 8, reset_value: 0x00, category: RegCategory::Gpio, description: "PORTB Bidirectional I/O Port (RB0 drives LED1)", fields: PIC_PORTB_FIELDS },
    RegisterDef { name: "INTCON", addr: 0x0B, alt_addr_label: Some("All Banks"), width_bits: 8, reset_value: 0x00, category: RegCategory::TimerSysTick, description: "Interrupt Control Register", fields: PIC_INTCON_FIELDS },
    RegisterDef { name: "OPTION_REG", addr: 0x81, alt_addr_label: Some("Bank 1"), width_bits: 8, reset_value: 0xFF, category: RegCategory::TimerSysTick, description: "Option & TMR0 Prescaler Control Register", fields: PIC_OPTION_FIELDS },
    RegisterDef { name: "TXSTA", addr: 0x98, alt_addr_label: Some("Bank 1"), width_bits: 8, reset_value: 0x02, category: RegCategory::Uart, description: "USART Transmit Status and Control Register", fields: PIC_TXSTA_FIELDS },
    RegisterDef { name: "RCSTA", addr: 0x18, alt_addr_label: Some("Bank 0"), width_bits: 8, reset_value: 0x00, category: RegCategory::Uart, description: "USART Receive Status and Control Register", fields: PIC_RCSTA_FIELDS },
    RegisterDef { name: "TXREG", addr: 0x19, alt_addr_label: Some("Bank 0"), width_bits: 8, reset_value: 0x00, category: RegCategory::Uart, description: "USART Transmit Data Register", fields: PIC_TXREG_FIELDS },
];

// ============================================================================
// ESP32-C3 (RISC-V RV32IMC) Register Definitions
// ============================================================================

const ESP_GPIO_OUT_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "GPIO0", bit_low: 0, bit_high: 0, access: AccessMode::Rw, description: "GPIO0 output value (drives 3D LED1!)", color_rgb: [34, 197, 94], enums: &[] },
    BitFieldDef { name: "GPIO1", bit_low: 1, bit_high: 1, access: AccessMode::Rw, description: "GPIO1 output value", color_rgb: [59, 130, 246], enums: &[] },
    BitFieldDef { name: "GPIO2..21", bit_low: 2, bit_high: 21, access: AccessMode::Rw, description: "GPIO2..GPIO21 output levels", color_rgb: [100, 116, 139], enums: &[] },
];

const ESP_GPIO_EN_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "EN0", bit_low: 0, bit_high: 0, access: AccessMode::Rw, description: "GPIO0 output driver enable", color_rgb: [34, 197, 94], enums: EN_DIS },
    BitFieldDef { name: "EN1", bit_low: 1, bit_high: 1, access: AccessMode::Rw, description: "GPIO1 output driver enable", color_rgb: [59, 130, 246], enums: EN_DIS },
    BitFieldDef { name: "EN2..21", bit_low: 2, bit_high: 21, access: AccessMode::Rw, description: "GPIO2..GPIO21 output enables", color_rgb: [100, 116, 139], enums: &[] },
];

const ESP_GPIO_IN_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "IN[21:0]", bit_low: 0, bit_high: 21, access: AccessMode::Ro, description: "Live sampled GPIO0..21 input values", color_rgb: [20, 184, 166], enums: &[] },
];

const ESP_UART0_FIFO_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "FIFO_BYTE", bit_low: 0, bit_high: 7, access: AccessMode::Rw, description: "UART0 TX/RX FIFO byte (writing emits UART byte)", color_rgb: [249, 115, 22], enums: &[] },
];

const ESP_UART0_CONF0_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "PARITY", bit_low: 0, bit_high: 0, access: AccessMode::Rw, description: "Parity mode (0=Even, 1=Odd)", color_rgb: [234, 179, 8], enums: &[] },
    BitFieldDef { name: "PARITY_EN", bit_low: 1, bit_high: 1, access: AccessMode::Rw, description: "Parity enable", color_rgb: [249, 115, 22], enums: EN_DIS },
    BitFieldDef { name: "BIT_NUM", bit_low: 2, bit_high: 3, access: AccessMode::Rw, description: "Data bit length", color_rgb: [34, 197, 94], enums: ESP_UART_BITS_ENUM },
    BitFieldDef { name: "STOP_BIT_NUM", bit_low: 4, bit_high: 5, access: AccessMode::Rw, description: "Stop bit length", color_rgb: [59, 130, 246], enums: ESP_UART_STOP_ENUM },
    BitFieldDef { name: "MEM_CLK_EN", bit_low: 28, bit_high: 28, access: AccessMode::Rw, description: "UART RAM clock enable", color_rgb: [20, 184, 166], enums: EN_DIS },
];

const ESP_SYS_CLK_FIELDS: &[BitFieldDef] = &[
    BitFieldDef { name: "SPI01_CLK", bit_low: 1, bit_high: 1, access: AccessMode::Rw, description: "SPI0/SPI1 clock enable", color_rgb: [59, 130, 246], enums: EN_DIS },
    BitFieldDef { name: "UART0_CLK", bit_low: 2, bit_high: 2, access: AccessMode::Rw, description: "UART0 peripheral clock enable", color_rgb: [34, 197, 94], enums: EN_DIS },
    BitFieldDef { name: "I2C0_CLK", bit_low: 7, bit_high: 7, access: AccessMode::Rw, description: "I2C0 peripheral clock enable", color_rgb: [168, 85, 247], enums: EN_DIS },
    BitFieldDef { name: "TIMG0_CLK", bit_low: 13, bit_high: 13, access: AccessMode::Rw, description: "Timer Group 0 clock enable", color_rgb: [234, 179, 8], enums: EN_DIS },
    BitFieldDef { name: "UART_MEM_CLK", bit_low: 24, bit_high: 24, access: AccessMode::Rw, description: "UART memory clock enable", color_rgb: [20, 184, 166], enums: EN_DIS },
];

pub const ESP32_REGISTERS: &[RegisterDef] = &[
    RegisterDef { name: "GPIO_ENABLE_REG", addr: 0x6000_4020, alt_addr_label: None, width_bits: 32, reset_value: 0x0000_0000, category: RegCategory::Gpio, description: "ESP32-C3 GPIO output enable register (bit 0 = GPIO0)", fields: ESP_GPIO_EN_FIELDS },
    RegisterDef { name: "GPIO_OUT_REG", addr: 0x6000_4004, alt_addr_label: None, width_bits: 32, reset_value: 0x0000_0000, category: RegCategory::Gpio, description: "ESP32-C3 GPIO output value register (bit 0 drives LED1)", fields: ESP_GPIO_OUT_FIELDS },
    RegisterDef { name: "GPIO_IN_REG", addr: 0x6000_403C, alt_addr_label: None, width_bits: 32, reset_value: 0x0000_0000, category: RegCategory::Gpio, description: "ESP32-C3 GPIO input data register", fields: ESP_GPIO_IN_FIELDS },
    RegisterDef { name: "UART0_FIFO_REG", addr: 0x6000_0000, alt_addr_label: None, width_bits: 32, reset_value: 0x0000_0000, category: RegCategory::Uart, description: "ESP32-C3 UART0 FIFO data register", fields: ESP_UART0_FIFO_FIELDS },
    RegisterDef { name: "UART0_CONF0_REG", addr: 0x6000_0020, alt_addr_label: None, width_bits: 32, reset_value: 0x1000_001C, category: RegCategory::Uart, description: "ESP32-C3 UART0 configuration register 0", fields: ESP_UART0_CONF0_FIELDS },
    RegisterDef { name: "SYSTEM_PERIP_CLK_EN0_REG", addr: 0x600C_0018, alt_addr_label: None, width_bits: 32, reset_value: 0x0100_2086, category: RegCategory::ClockRcc, description: "ESP32-C3 peripheral clock enable register 0", fields: ESP_SYS_CLK_FIELDS },
];

/// Returns all datasheet-verified register definitions for a given `McuArch`.
pub fn registers_for_arch(arch: McuArch) -> &'static [RegisterDef] {
    match arch {
        McuArch::ArmCortexM => ARM_REGISTERS,
        McuArch::Avr8 | McuArch::Arduino => AVR_REGISTERS,
        McuArch::Pic14 => PIC_REGISTERS,
        McuArch::Esp32Rv32 | McuArch::EspIdf => ESP32_REGISTERS,
    }
}

/// Finds a register by name (case-insensitive) or hex address (`"0x40020000"`).
pub fn find_register(arch: McuArch, target: &str) -> Option<&'static RegisterDef> {
    let regs = registers_for_arch(arch);
    let q = target.trim();
    if let Some(hex_str) = q.strip_prefix("0x").or_else(|| q.strip_prefix("0X")) {
        if let Ok(addr) = u32::from_str_radix(&hex_str.replace('_', ""), 16) {
            return regs.iter().find(|r| r.addr == addr);
        }
    }
    regs.iter().find(|r| r.name.eq_ignore_ascii_case(q))
}

/// Generates ready-to-compile C initialization code for a register value in the active architecture's idiom.
pub fn generate_register_code(arch: McuArch, reg: &RegisterDef, val: u32) -> String {
    let val = val & reg.value_mask();
    let mut active_notes = Vec::new();
    for f in reg.fields {
        let fv = f.extract(val);
        if let Some(lbl) = f.decode_label(val) {
            active_notes.push(format!("{}={}", f.name, lbl));
        } else if fv != 0 {
            active_notes.push(format!("{}=0x{:X}", f.name, fv));
        }
    }
    let summary = if active_notes.is_empty() {
        "all fields 0".to_string()
    } else {
        active_notes.into_iter().take(4).collect::<Vec<_>>().join(", ")
    };

    match arch {
        McuArch::ArmCortexM => {
            if let Some((periph, member)) = reg.name.split_once('_') {
                let periph_ptr = if periph == "SYST" { "SysTick" } else { periph };
                let member_id = if periph == "SYST" && member == "CSR" { "CTRL" } else { member };
                format!(
                    "/* {} @ 0x{:08X} ({}) */\n{}->{} = 0x{:08X}U;\n",
                    reg.name, reg.addr, summary, periph_ptr, member_id, val
                )
            } else {
                format!(
                    "/* {} @ 0x{:08X} ({}) */\n*(volatile uint32_t *)0x{:08X}U = 0x{:08X}U;\n",
                    reg.name, reg.addr, summary, reg.addr, val
                )
            }
        }
        McuArch::Avr8 | McuArch::Arduino => {
            format!(
                "/* {} @ 0x{:02X} ({}) */\n{} = 0x{:02X}; // 0b{:08b}\n",
                reg.name, reg.addr, summary, reg.name, val & 0xFF, val & 0xFF
            )
        }
        McuArch::Pic14 => {
            format!(
                "/* {} @ 0x{:02X} ({}) */\n{} = 0x{:02X}; // 0b{:08b}\n",
                reg.name, reg.addr, summary, reg.name, val & 0xFF, val & 0xFF
            )
        }
        McuArch::Esp32Rv32 | McuArch::EspIdf => {
            format!(
                "/* {} @ 0x{:08X} ({}) */\nREG_WRITE(0x{:08X}U, 0x{:08X}U);\n",
                reg.name, reg.addr, summary, reg.addr, val
            )
        }
    }
}
