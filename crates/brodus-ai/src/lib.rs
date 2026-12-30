//! Brodus Embedded AI Assistant (`brodus-ai`) — BYOK + Custom Providers + Datasheet Puller + Full App Control.
//!
//! Features:
//! - **BYOK & Custom Providers**: OpenAI, Anthropic (Claude), Google Gemini, OpenRouter, Ollama Local,
//!   and arbitrary Custom OpenAI/Anthropic/Gemini-compatible endpoints with local OS config persistence.
//! - **Component & MCU Datasheet Knowledge Base + Live Puller**: Built-in offline-first database of
//!   16 core MCUs & discrete/analog components (STM32F407VG, STM32F103C8, ATmega328P, ESP32-C3,
//!   PIC16F877A, PIC16F84A, RP2040, NE555, LM358, 2N7000, IRF540N, 1N4148, 2N2222, L7805, AMS1117-3.3,
//!   SSD1306) plus live HTTP datasheet fetching & local caching.
//! - **Non-Blocking Full-App-Control Agent Loop**: Runs HTTP requests on a background `std::thread`
//!   communicating with `egui` via `mpsc::channel` so the UI stays 60fps responsive while executing
//!   multi-step tool calls across schematics, SPICE, 3D live simulation, PCB, Registers, and IDE.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

// ============================================================================
// 1. BYOK & Custom Provider Configuration
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireProtocol {
    OpenAiCompat,
    AnthropicMessages,
    GoogleGemini,
}

impl WireProtocol {
    pub fn label(self) -> &'static str {
        match self {
            Self::OpenAiCompat => "OpenAI-Compatible (/chat/completions)",
            Self::AnthropicMessages => "Anthropic Messages (/v1/messages)",
            Self::GoogleGemini => "Google Gemini (:generateContent)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderPreset {
    OpenAI,
    Anthropic,
    GoogleGemini,
    OpenRouter,
    OllamaLocal,
    Custom,
}

impl ProviderPreset {
    pub fn all() -> &'static [ProviderPreset] {
        &[
            Self::OpenAI,
            Self::Anthropic,
            Self::GoogleGemini,
            Self::OpenRouter,
            Self::OllamaLocal,
            Self::Custom,
        ]
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::OpenAI => "OpenAI",
            Self::Anthropic => "Anthropic (Claude)",
            Self::GoogleGemini => "Google Gemini",
            Self::OpenRouter => "OpenRouter",
            Self::OllamaLocal => "Ollama / Local",
            Self::Custom => "Custom Provider",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiProviderConfig {
    pub preset: ProviderPreset,
    pub protocol: WireProtocol,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub max_tokens: u32,
    pub temperature: f32,
    pub timeout_secs: u64,
    #[serde(default)]
    pub extra_headers: Vec<(String, String)>,
}

impl Default for AiProviderConfig {
    fn default() -> Self {
        Self::from_preset(ProviderPreset::OpenAI)
    }
}

impl AiProviderConfig {
    pub fn from_preset(preset: ProviderPreset) -> Self {
        match preset {
            ProviderPreset::OpenAI => Self {
                preset,
                protocol: WireProtocol::OpenAiCompat,
                base_url: "https://api.openai.com/v1".into(),
                api_key: String::new(),
                model: "gpt-4.1".into(),
                max_tokens: 4096,
                temperature: 0.2,
                timeout_secs: 60,
                extra_headers: vec![],
            },
            ProviderPreset::Anthropic => Self {
                preset,
                protocol: WireProtocol::AnthropicMessages,
                base_url: "https://api.anthropic.com".into(),
                api_key: String::new(),
                model: "claude-sonnet-4-20250514".into(),
                max_tokens: 4096,
                temperature: 0.2,
                timeout_secs: 60,
                extra_headers: vec![],
            },
            ProviderPreset::GoogleGemini => Self {
                preset,
                protocol: WireProtocol::GoogleGemini,
                base_url: "https://generativelanguage.googleapis.com".into(),
                api_key: String::new(),
                model: "gemini-2.5-flash".into(),
                max_tokens: 4096,
                temperature: 0.2,
                timeout_secs: 60,
                extra_headers: vec![],
            },
            ProviderPreset::OpenRouter => Self {
                preset,
                protocol: WireProtocol::OpenAiCompat,
                base_url: "https://openrouter.ai/api/v1".into(),
                api_key: String::new(),
                model: "anthropic/claude-sonnet-4".into(),
                max_tokens: 4096,
                temperature: 0.2,
                timeout_secs: 60,
                extra_headers: vec![("X-Title".into(), "Brodus EDA".into())],
            },
            ProviderPreset::OllamaLocal => Self {
                preset,
                protocol: WireProtocol::OpenAiCompat,
                base_url: "http://127.0.0.1:11434/v1".into(),
                api_key: "ollama".into(),
                model: "qwen2.5-coder:7b".into(),
                max_tokens: 4096,
                temperature: 0.2,
                timeout_secs: 120,
                extra_headers: vec![],
            },
            ProviderPreset::Custom => Self {
                preset,
                protocol: WireProtocol::OpenAiCompat,
                base_url: "http://127.0.0.1:8080/v1".into(),
                api_key: String::new(),
                model: "custom-model".into(),
                max_tokens: 4096,
                temperature: 0.2,
                timeout_secs: 90,
                extra_headers: vec![],
            },
        }
    }

    pub fn config_path() -> Option<PathBuf> {
        let dirs = directories::ProjectDirs::from("dev", "brodus", "Brodus")?;
        Some(dirs.config_dir().join("ai_config.json"))
    }

    pub fn load_local() -> Self {
        if let Some(path) = Self::config_path() {
            if let Ok(raw) = std::fs::read_to_string(path) {
                if let Ok(cfg) = serde_json::from_str::<Self>(&raw) {
                    return cfg;
                }
            }
        }
        Self::default()
    }

    pub fn save_local(&self) -> Result<PathBuf, String> {
        let path = Self::config_path().ok_or("Could not resolve OS config directory")?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&path, json).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(path)
    }

    pub fn masked_api_key(&self) -> String {
        let len = self.api_key.chars().count();
        if len == 0 {
            "(not set)".into()
        } else if len <= 8 {
            "*".repeat(len)
        } else {
            let prefix: String = self.api_key.chars().take(4).collect();
            let suffix: String = self.api_key.chars().skip(len - 4).collect();
            format!("{prefix}****{suffix}")
        }
    }
}

// ============================================================================
// 2. Component & MCU Datasheet Knowledge Base + Live Puller
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatasheetEntry {
    pub part_number: String,
    pub manufacturer: String,
    pub category: String,
    pub supply_voltage: String,
    pub max_current: String,
    pub package_pinout: Vec<String>,
    pub key_specs: Vec<(String, String)>,
    pub register_bases: Vec<(String, String)>,
    pub typical_circuits: Vec<String>,
    pub official_url: String,
    pub live_excerpt: Option<String>,
    pub fetched_unix_ts: Option<u64>,
}

pub struct DatasheetManager {
    agent: ureq::Agent,
    cache_dir: Option<PathBuf>,
    builtin: Vec<DatasheetEntry>,
}

impl Default for DatasheetManager {
    fn default() -> Self {
        Self::new()
    }
}

impl DatasheetManager {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(8))
            .timeout_read(Duration::from_secs(15))
            .user_agent("Brodus-EDA/0.8 (+https://github.com/ahmedtariqh/Brodus)")
            .build();
        let cache_dir = directories::ProjectDirs::from("dev", "brodus", "Brodus")
            .map(|d| d.cache_dir().join("datasheets"));
        Self {
            agent,
            cache_dir,
            builtin: builtin_datasheets(),
        }
    }

    pub fn all_builtin(&self) -> &[DatasheetEntry] {
        &self.builtin
    }

    pub fn search_builtin(&self, query: &str) -> Vec<DatasheetEntry> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return self.builtin.clone();
        }
        self.builtin
            .iter()
            .filter(|d| {
                d.part_number.to_ascii_lowercase().contains(&q)
                    || d.manufacturer.to_ascii_lowercase().contains(&q)
                    || d.category.to_ascii_lowercase().contains(&q)
            })
            .cloned()
            .collect()
    }

    /// Looks up a component or MCU datasheet: built-in DB -> local cache -> optional live pull.
    pub fn lookup(&self, query: &str, pull_live: bool, custom_url: Option<&str>) -> Result<DatasheetEntry, String> {
        let q_norm = query.trim().to_ascii_uppercase();
        let mut entry = self
            .builtin
            .iter()
            .find(|d| {
                let p = d.part_number.to_ascii_uppercase();
                p == q_norm || p.contains(&q_norm) || q_norm.contains(&p)
            })
            .cloned();

        // Check local disk cache
        if let Some(dir) = &self.cache_dir {
            let safe_name: String = q_norm
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect();
            let cache_file = dir.join(format!("{safe_name}.json"));
            if entry.is_none() || (!pull_live && cache_file.exists()) {
                if let Ok(raw) = std::fs::read_to_string(&cache_file) {
                    if let Ok(cached) = serde_json::from_str::<DatasheetEntry>(&raw) {
                        if !pull_live {
                            return Ok(cached);
                        }
                        entry = Some(cached);
                    }
                }
            }
        }

        let target_url = custom_url
            .filter(|u| !u.trim().is_empty())
            .map(|s| s.to_string())
            .or_else(|| entry.as_ref().map(|e| e.official_url.clone()));

        if pull_live {
            if let Some(url) = target_url {
                if let Ok(excerpt) = self.fetch_url_excerpt(&url) {
                    let now = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    let mut updated = entry.unwrap_or_else(|| DatasheetEntry {
                        part_number: query.trim().to_string(),
                        manufacturer: "Live Fetched".into(),
                        category: "Component / MCU".into(),
                        supply_voltage: "See live excerpt".into(),
                        max_current: "See live excerpt".into(),
                        package_pinout: vec![],
                        key_specs: vec![],
                        register_bases: vec![],
                        typical_circuits: vec![],
                        official_url: url.clone(),
                        live_excerpt: None,
                        fetched_unix_ts: None,
                    });
                    updated.official_url = url;
                    updated.live_excerpt = Some(excerpt);
                    updated.fetched_unix_ts = Some(now);
                    self.save_cache(&updated);
                    return Ok(updated);
                }
            }
        }

        entry.ok_or_else(|| {
            format!(
                "Part '{query}' not found in built-in database. Pass a direct datasheet URL with pull_live=true to ingest it."
            )
        })
    }

    fn save_cache(&self, entry: &DatasheetEntry) {
        if let Some(dir) = &self.cache_dir {
            let _ = std::fs::create_dir_all(dir);
            let safe_name: String = entry
                .part_number
                .to_ascii_uppercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect();
            if let Ok(json) = serde_json::to_string_pretty(entry) {
                let _ = std::fs::write(dir.join(format!("{safe_name}.json")), json);
            }
        }
    }

    fn fetch_url_excerpt(&self, url: &str) -> Result<String, String> {
        let resp = self
            .agent
            .get(url)
            .call()
            .map_err(|e| format!("Datasheet fetch failed: {e}"))?;
        let content_type = resp.content_type().to_ascii_lowercase();
        let mut buf = Vec::new();
        resp.into_reader()
            .take(65_536)
            .read_to_end(&mut buf)
            .map_err(|e| e.to_string())?;

        if content_type.contains("pdf") || buf.starts_with(b"%PDF") {
            let raw = String::from_utf8_lossy(&buf);
            let version = raw.lines().next().unwrap_or("%PDF").trim();
            let printable: String = raw
                .chars()
                .filter(|c| c.is_ascii_graphic() || *c == ' ')
                .take(800)
                .collect();
            Ok(format!(
                "Verified PDF datasheet reachable ({version}, sampled {} bytes). Metadata preview: {}",
                buf.len(),
                printable.trim()
            ))
        } else {
            let html = String::from_utf8_lossy(&buf);
            Ok(strip_html_tags(&html, 1200))
        }
    }
}

fn strip_html_tags(html: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(max_chars.min(html.len()));
    let mut in_tag = false;
    let mut last_space = true;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => {
                if ch.is_whitespace() {
                    if !last_space {
                        out.push(' ');
                        last_space = true;
                    }
                } else {
                    out.push(ch);
                    last_space = false;
                }
                if out.len() >= max_chars {
                    break;
                }
            }
            _ => {}
        }
    }
    out.trim().to_string()
}

pub fn builtin_datasheets() -> Vec<DatasheetEntry> {
    vec![
        DatasheetEntry {
            part_number: "STM32F407VG".into(),
            manufacturer: "STMicroelectronics".into(),
            category: "MCU (ARM Cortex-M4F 32-bit)".into(),
            supply_voltage: "1.8V - 3.6V (typical 3.3V)".into(),
            max_current: "25 mA per GPIO (120 mA VDD total)".into(),
            package_pinout: vec!["LQFP100: PA0..PA15, PB0..PB15, PC0..PC15, PD0..PD15, PE0..PE15".into(), "SWDIO=PA13, SWCLK=PA14, USART1_TX=PA9, USART1_RX=PA10".into()],
            key_specs: vec![("Core".into(), "ARM Cortex-M4F @ 168 MHz".into()), ("Flash / SRAM".into(), "1 MB Flash / 192+4 KB SRAM".into()), ("Peripherals".into(), "3x12-bit ADC, 3xI2C, 3xSPI, 4xUSART, 2xCAN, USB OTG, Ethernet".into())],
            register_bases: vec![("RCC".into(), "0x40023800".into()), ("GPIOA".into(), "0x40020000".into()), ("USART1".into(), "0x40011000".into()), ("TIM2".into(), "0x40000000".into()), ("SysTick".into(), "0xE000E010".into())],
            typical_circuits: vec!["100nF decoupling per VDD pin + 2.2uF on VCAP1/VCAP2, 8 MHz HSE crystal".into()],
            official_url: "https://www.st.com/resource/en/datasheet/dm00037051.pdf".into(),
            live_excerpt: None,
            fetched_unix_ts: None,
        },
        DatasheetEntry {
            part_number: "STM32F103C8".into(),
            manufacturer: "STMicroelectronics".into(),
            category: "MCU (ARM Cortex-M3 32-bit)".into(),
            supply_voltage: "2.0V - 3.6V (typical 3.3V)".into(),
            max_current: "25 mA per GPIO".into(),
            package_pinout: vec!["LQFP48 (BluePill): PA0..PA15, PB0..PB15, PC13 (LED), PC14/15 (LSE)".into()],
            key_specs: vec![("Core".into(), "ARM Cortex-M3 @ 72 MHz".into()), ("Flash / SRAM".into(), "64 KB Flash / 20 KB SRAM".into()), ("Peripherals".into(), "2x12-bit ADC, 2xI2C, 2xSPI, 3xUSART, CAN, USB FS".into())],
            register_bases: vec![("RCC".into(), "0x40021000".into()), ("GPIOA".into(), "0x40010800".into()), ("USART1".into(), "0x40013800".into())],
            typical_circuits: vec!["1.5k pull-up on USB D+ (PA12), 10k pull-down on BOOT0".into()],
            official_url: "https://www.st.com/resource/en/datasheet/stm32f103c8.pdf".into(),
            live_excerpt: None,
            fetched_unix_ts: None,
        },
        DatasheetEntry {
            part_number: "ATmega328P".into(),
            manufacturer: "Microchip".into(),
            category: "MCU (AVR 8-bit)".into(),
            supply_voltage: "1.8V - 5.5V (Arduino Uno: 5.0V)".into(),
            max_current: "40 mA abs max per I/O pin (20 mA recommended)".into(),
            package_pinout: vec!["DIP-28: PB0..PB5 (D8..D13), PC0..PC5 (A0..A5), PD0..PD7 (D0..D7)".into(), "1: RESET, 7: VCC, 8: GND, 9/10: XTAL1/2, 19: PB5 (SCK/D13)".into()],
            key_specs: vec![("Core".into(), "8-bit AVR @ up to 20 MHz (16 MHz Uno)".into()), ("Flash / SRAM / EEPROM".into(), "32 KB / 2 KB / 1 KB".into()), ("ADC".into(), "10-bit SAR (6 ch DIP / 8 ch TQFP)".into())],
            register_bases: vec![("PINB/DDRB/PORTB".into(), "0x23 / 0x24 / 0x25".into()), ("DDRD/PORTD".into(), "0x2A / 0x2B".into()), ("UCSR0A/B".into(), "0xC0 / 0xC1".into())],
            typical_circuits: vec!["16 MHz crystal + 2x22pF caps, 10k RESET pull-up, 100nF AVCC/VCC bypass".into()],
            official_url: "https://www.microchip.com/en-us/product/atmega328p".into(),
            live_excerpt: None,
            fetched_unix_ts: None,
        },
        DatasheetEntry {
            part_number: "ESP32-C3".into(),
            manufacturer: "Espressif".into(),
            category: "SoC (RISC-V RV32IMC + Wi-Fi/BLE)".into(),
            supply_voltage: "3.0V - 3.6V (typical 3.3V)".into(),
            max_current: "40 mA max GPIO source / 28 mA sink; 500 mA peak RF TX".into(),
            package_pinout: vec!["QFN32: 22 GPIOs (GPIO0..GPIO21), GPIO18/19 USB-JTAG, GPIO20/21 UART0".into()],
            key_specs: vec![("Core".into(), "32-bit RISC-V @ 160 MHz".into()), ("Memory".into(), "384 KB ROM / 400 KB SRAM".into()), ("Wireless".into(), "2.4 GHz Wi-Fi 802.11b/g/n + Bluetooth 5 (LE)".into())],
            register_bases: vec![("GPIO_OUT_REG".into(), "0x60004004".into()), ("GPIO_ENABLE_REG".into(), "0x60004020".into()), ("UART0_FIFO_REG".into(), "0x60000000".into()), ("SYSTEM_PERIP_CLK_EN0".into(), "0x600C0018".into())],
            typical_circuits: vec!["10uF + 100nF bulk/decoupling on 3V3, 10k RC reset on CHIP_EN, 40 MHz crystal".into()],
            official_url: "https://documentation.espressif.com/esp32-c3_datasheet_en.pdf".into(),
            live_excerpt: None,
            fetched_unix_ts: None,
        },
        DatasheetEntry {
            part_number: "PIC16F877A".into(),
            manufacturer: "Microchip".into(),
            category: "MCU (PIC14 8-bit)".into(),
            supply_voltage: "2.0V - 5.5V".into(),
            max_current: "25 mA per I/O pin".into(),
            package_pinout: vec!["DIP-40: 33 I/O across PORTA..PORTE, RB0..RB7 on pins 33..40, MCLR pin 1".into()],
            key_specs: vec![("Core".into(), "Mid-range 14-bit PIC @ DC-20 MHz".into()), ("Memory".into(), "8K x 14 Flash / 368 B RAM / 256 B EEPROM".into()), ("Peripherals".into(), "8-ch 10-bit ADC, MSSP (SPI/I2C), USART, 2xCCP".into())],
            register_bases: vec![("STATUS".into(), "0x03".into()), ("PORTB".into(), "0x06".into()), ("TRISB (Bank 1)".into(), "0x86".into()), ("TXREG".into(), "0x19".into())],
            typical_circuits: vec!["Note: TRISB=0 configures Output, TRISB=1 configures Input".into()],
            official_url: "https://www.microchip.com/en-us/product/pic16f877a".into(),
            live_excerpt: None,
            fetched_unix_ts: None,
        },
        DatasheetEntry {
            part_number: "PIC16F84A".into(),
            manufacturer: "Microchip".into(),
            category: "MCU (PIC14 8-bit)".into(),
            supply_voltage: "2.0V - 5.5V".into(),
            max_current: "25 mA per I/O pin".into(),
            package_pinout: vec!["DIP-18: 13 I/O (RA0..RA4, RB0..RB7), 4: MCLR, 5: VSS, 14: VDD".into()],
            key_specs: vec![("Flash / RAM / EEPROM".into(), "1024 words / 68 B / 64 B".into())],
            register_bases: vec![("STATUS".into(), "0x03".into()), ("PORTB".into(), "0x06".into()), ("TRISB".into(), "0x86".into())],
            typical_circuits: vec!["4 MHz crystal + 2x22pF caps, 10k MCLR pull-up".into()],
            official_url: "https://www.microchip.com/en-us/product/pic16f84a".into(),
            live_excerpt: None,
            fetched_unix_ts: None,
        },
        DatasheetEntry {
            part_number: "RP2040".into(),
            manufacturer: "Raspberry Pi".into(),
            category: "MCU (Dual ARM Cortex-M0+)".into(),
            supply_voltage: "1.8V - 3.3V I/O (1.1V internal VREG)".into(),
            max_current: "12 mA programmable drive strength per GPIO (50 mA total)".into(),
            package_pinout: vec!["QFN-56: 30 GPIOs (26 on Pico), 4x 12-bit ADC, 2x PIO (8 state machines)".into()],
            key_specs: vec![("Core".into(), "Dual Cortex-M0+ @ 133 MHz".into()), ("SRAM".into(), "264 KB in 6 independent banks".into())],
            register_bases: vec![("SIO".into(), "0xD0000000".into()), ("IO_BANK0".into(), "0x40014000".into()), ("UART0".into(), "0x40034000".into())],
            typical_circuits: vec!["External QSPI Flash (W25Q16JV), 12 MHz crystal, 27R USB series resistors".into()],
            official_url: "https://pip.raspberrypi.com/documents/RP-008371-DS-rp2040-datasheet.pdf".into(),
            live_excerpt: None,
            fetched_unix_ts: None,
        },
        DatasheetEntry {
            part_number: "NE555".into(),
            manufacturer: "Texas Instruments".into(),
            category: "Analog Precision Timer".into(),
            supply_voltage: "4.5V - 16V".into(),
            max_current: "200 mA output sink/source".into(),
            package_pinout: vec!["1: GND, 2: TRIG, 3: OUT, 4: RESET, 5: CONT, 6: THRES, 7: DISCH, 8: VCC".into()],
            key_specs: vec![("Astable Freq".into(), "f = 1.44 / ((R1 + 2*R2) * C)".into()), ("Monostable Pulse".into(), "t = 1.1 * R * C".into())],
            register_bases: vec![],
            typical_circuits: vec!["10nF bypass on pin 5 (CONT) to GND for noise immunity".into()],
            official_url: "https://www.ti.com/lit/ds/symlink/ne555.pdf".into(),
            live_excerpt: None,
            fetched_unix_ts: None,
        },
        DatasheetEntry {
            part_number: "LM358".into(),
            manufacturer: "Texas Instruments".into(),
            category: "Dual Operational Amplifier".into(),
            supply_voltage: "3V - 36V single supply (or +/-1.5V to +/-18V)".into(),
            max_current: "300 uA/ch quiescent; ~20 mA output source".into(),
            package_pinout: vec!["1: OUT1, 2: IN1-, 3: IN1+, 4: GND, 5: IN2+, 6: IN2-, 7: OUT2, 8: VCC".into()],
            key_specs: vec![("GBW".into(), "1.2 MHz".into()), ("Input CM Range".into(), "Includes GND (0V to VCC - 1.5V)".into())],
            register_bases: vec![],
            typical_circuits: vec!["Inverting amp: Gain = -Rf/Rin; Non-inverting: Gain = 1 + Rf/Rg".into()],
            official_url: "https://www.ti.com/lit/ds/symlink/lm358.pdf".into(),
            live_excerpt: None,
            fetched_unix_ts: None,
        },
        DatasheetEntry {
            part_number: "2N7000".into(),
            manufacturer: "onsemi".into(),
            category: "N-Channel Small-Signal MOSFET".into(),
            supply_voltage: "VDS max 60V, VGS max +/-20V, Vth typ 2.1V".into(),
            max_current: "200 mA continuous (500 mA pulsed)".into(),
            package_pinout: vec!["TO-92: 1: Source, 2: Gate, 3: Drain".into()],
            key_specs: vec![("RDS(on)".into(), "~1.8 - 5 Ohm @ VGS=10V".into())],
            register_bases: vec![],
            typical_circuits: vec!["Low-side logic-level LED/relay switch with 10k gate pull-down".into()],
            official_url: "https://www.onsemi.com/download/data-sheet/pdf/nds7002a-d.pdf".into(),
            live_excerpt: None,
            fetched_unix_ts: None,
        },
        DatasheetEntry {
            part_number: "IRF540N".into(),
            manufacturer: "Infineon".into(),
            category: "N-Channel Power MOSFET".into(),
            supply_voltage: "VDS max 100V, VGS max +/-20V, Vth 2.0-4.0V".into(),
            max_current: "33 A continuous @ 25C".into(),
            package_pinout: vec!["TO-220: 1: Gate, 2: Drain (Tab), 3: Source".into()],
            key_specs: vec![("RDS(on)".into(), "44 mOhm @ VGS=10V".into())],
            register_bases: vec![],
            typical_circuits: vec!["Use 10V gate driver for full saturation; add flyback diode on inductive loads".into()],
            official_url: "https://www.infineon.com/assets/row/public/documents/24/49/infineon-irf540n-datasheet-en.pdf".into(),
            live_excerpt: None,
            fetched_unix_ts: None,
        },
        DatasheetEntry {
            part_number: "1N4148".into(),
            manufacturer: "onsemi".into(),
            category: "Fast Switching Signal Diode".into(),
            supply_voltage: "VRRM 100V, Vf ~0.72V @ 10 mA".into(),
            max_current: "200 mA continuous (450 mA peak)".into(),
            package_pinout: vec!["DO-35 / SOD-323: 1: Anode, 2: Cathode (band)".into()],
            key_specs: vec![("trr".into(), "< 4.0 ns".into())],
            register_bases: vec![],
            typical_circuits: vec!["Clamping, logic OR-ing, small-signal rectification".into()],
            official_url: "https://www.onsemi.com/download/data-sheet/pdf/1n4148ws-d.pdf".into(),
            live_excerpt: None,
            fetched_unix_ts: None,
        },
        DatasheetEntry {
            part_number: "2N2222".into(),
            manufacturer: "onsemi".into(),
            category: "NPN General Purpose BJT".into(),
            supply_voltage: "VCEO 40V, VBE(sat) ~0.7V".into(),
            max_current: "600 mA collector continuous".into(),
            package_pinout: vec!["TO-92 (P2N2222A): 1: Collector, 2: Base, 3: Emitter".into()],
            key_specs: vec![("hFE (Beta)".into(), "100 - 300 @ IC=150mA".into()), ("fT".into(), "300 MHz".into())],
            register_bases: vec![],
            typical_circuits: vec!["Base resistor Rb = (Vdrive - 0.7) / (Ic / 10) for hard saturation".into()],
            official_url: "https://www.onsemi.com/download/data-sheet/pdf/p2n2222a-d.pdf".into(),
            live_excerpt: None,
            fetched_unix_ts: None,
        },
        DatasheetEntry {
            part_number: "L7805".into(),
            manufacturer: "STMicroelectronics".into(),
            category: "5V Linear Voltage Regulator".into(),
            supply_voltage: "Vin 7V - 35V -> Vout 5.0V (+/-2%)".into(),
            max_current: "1.5 A (with adequate heatsink)".into(),
            package_pinout: vec!["TO-220: 1: Input, 2: GND (Tab), 3: Output".into()],
            key_specs: vec![("Dropout".into(), "~2.0V".into()), ("Protection".into(), "Thermal shutdown & SOA current limit".into())],
            register_bases: vec![],
            typical_circuits: vec!["Ci = 0.33uF at Input, Co = 0.1uF at Output close to pins".into()],
            official_url: "https://www.st.com/resource/en/datasheet/l78.pdf".into(),
            live_excerpt: None,
            fetched_unix_ts: None,
        },
        DatasheetEntry {
            part_number: "AMS1117-3.3".into(),
            manufacturer: "Advanced Monolithic Systems".into(),
            category: "3.3V LDO Voltage Regulator".into(),
            supply_voltage: "Vin 4.5V - 15V -> Vout 3.3V (+/-1.5%)".into(),
            max_current: "1.0 A".into(),
            package_pinout: vec!["SOT-223: 1: GND, 2: VOUT (Tab), 3: VIN".into()],
            key_specs: vec![("Dropout".into(), "~1.1V @ 800mA".into())],
            register_bases: vec![],
            typical_circuits: vec!["10uF tantalum/ceramic on VIN and 22uF on VOUT for LDO stability".into()],
            official_url: "https://media.digikey.com/pdf/Data%20Sheets/UTD%20Semi%20PDFs/AMS1117.pdf".into(),
            live_excerpt: None,
            fetched_unix_ts: None,
        },
        DatasheetEntry {
            part_number: "SSD1306".into(),
            manufacturer: "Solomon Systech".into(),
            category: "128x64 OLED Display Controller".into(),
            supply_voltage: "VDD 1.65V - 3.3V, VBAT 3.3V - 4.2V".into(),
            max_current: "~20 mA typical all-pixels-on".into(),
            package_pinout: vec!["I2C module: GND, VCC, SCL, SDA (default addr 0x3C or 0x3D)".into()],
            key_specs: vec![("Resolution".into(), "128x64 monochrome dot matrix".into()), ("Interfaces".into(), "I2C, 4-wire SPI, 6800/8080".into())],
            register_bases: vec![],
            typical_circuits: vec!["4.7k I2C pull-ups on SDA/SCL to 3.3V; internal charge pump enabled via cmd 0x8D 0x14".into()],
            official_url: "https://cdn-shop.adafruit.com/datasheets/SSD1306.pdf".into(),
            live_excerpt: None,
            fetched_unix_ts: None,
        },
    ]
}

// ============================================================================
// 3. Full App Control Tool Definitions & Multi-Protocol Wire Engine
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolResult {
    pub call_id: String,
    pub name: String,
    pub output: Value,
    pub is_error: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ChatRole {
    User,
    Assistant,
    ToolLog,
    SystemError,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub text: String,
}

/// Complete list of Brodus tools controllable by the Embedded AI Assistant.
pub fn brodus_app_tool_specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "project_inspect".into(),
            description: "Inspect the active schematic/PCB project, component list, nets, active MCU, and active UI tab.".into(),
            parameters: json!({ "type": "object", "properties": {} }),
        },
        ToolSpec {
            name: "project_load_demo".into(),
            description: "Load a built-in golden demo circuit ('mcu_3d_live', 'rc_filter', 'diode_rectifier', 'opamp_inverter', 'mcu_blink_rc', 'mosfet_switch').".into(),
            parameters: json!({
                "type": "object",
                "properties": { "demo": { "type": "string" } },
                "required": ["demo"]
            }),
        },
        ToolSpec {
            name: "component_add".into(),
            description: "Add a component to schematic and PCB (kind: resistor, capacitor, inductor, diode, led, push_button, bjt_npn, mosfet_n, mosfet_p, opamp, mcu, vsource, pulse, gnd).".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "kind": { "type": "string" },
                    "value": { "type": "string" },
                    "x": { "type": "number" },
                    "y": { "type": "number" }
                },
                "required": ["id", "kind"]
            }),
        },
        ToolSpec {
            name: "wire_add".into(),
            description: "Connect two component pins ('REF:PIN') on the schematic with an optional net name.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "from": { "type": "string" },
                    "to": { "type": "string" },
                    "net": { "type": "string" }
                },
                "required": ["from", "to"]
            }),
        },
        ToolSpec {
            name: "sim_run_dc".into(),
            description: "Run SPICE DC operating point simulation on the active circuit.".into(),
            parameters: json!({ "type": "object", "properties": {} }),
        },
        ToolSpec {
            name: "sim_live_control".into(),
            description: "Control the live 3D PCB & Multi-MCU simulation: action = 'play'|'pause'|'step'|'reset'|'switch_mcu'|'toggle_button'.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string" },
                    "arch": { "type": "string", "description": "avr8, arduino, arm_cortex_m, pic14, esp32_rv32, esp_idf" },
                    "button_id": { "type": "string" }
                },
                "required": ["action"]
            }),
        },
        ToolSpec {
            name: "pcb_autoroute_and_drc".into(),
            description: "Run PCB autorouter (or DRC check only if autoroute=false) and report violations & routed nets.".into(),
            parameters: json!({
                "type": "object",
                "properties": { "autoroute": { "type": "boolean" } }
            }),
        },
        ToolSpec {
            name: "reg_list".into(),
            description: "List hardware registers and current live hex values for the active MCU architecture.".into(),
            parameters: json!({
                "type": "object",
                "properties": { "category": { "type": "string", "description": "Optional: gpio, clock_rcc, uart, timer_sys_tick" } }
            }),
        },
        ToolSpec {
            name: "reg_write".into(),
            description: "Write a value (or set/clear specific bits) on a live MCU register by name (e.g. 'GPIOA_ODR', 'PORTB') or hex address.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "target": { "type": "string" },
                    "value": { "type": "integer" },
                    "inject_code": { "type": "boolean", "description": "If true, also appends C init code to the active IDE file." }
                },
                "required": ["target", "value"]
            }),
        },
        ToolSpec {
            name: "ide_action".into(),
            description: "Control the PlatformIO-style Embedded IDE: action = 'init_board'|'build'|'check'|'test'|'add_lib'|'write_file'.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string" },
                    "board": { "type": "string" },
                    "framework": { "type": "string" },
                    "lib": { "type": "string" },
                    "file": { "type": "string" },
                    "content": { "type": "string" }
                },
                "required": ["action"]
            }),
        },
        ToolSpec {
            name: "datasheet_lookup".into(),
            description: "Pull electrical specs, pinout, register base addresses, and official datasheet URL for any MCU or component (supports live HTTP fetch).".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "part": { "type": "string" },
                    "pull_live": { "type": "boolean" },
                    "url": { "type": "string" }
                },
                "required": ["part"]
            }),
        },
        ToolSpec {
            name: "saturn_pcb_calc".into(),
            description: "Run any Saturn PCB Toolkit engineering calculator ('conductor', 'impedance', 'diff_pair', 'via', 'spacing', 'padstack_bga', 'pdn', 'inductor', 'rf_misc').".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "calc": { "type": "string" },
                    "width_mm": { "type": "number" },
                    "height_mm": { "type": "number" },
                    "spacing_mm": { "type": "number" },
                    "copper_oz": { "type": "number" },
                    "er": { "type": "number" },
                    "voltage": { "type": "number" },
                    "target_z0": { "type": "number" }
                },
                "required": ["calc"]
            }),
        },
        ToolSpec {
            name: "rtos_simso_run".into(),
            description: "Run the SimSo multiprocessor RTOS simulator, analytical schedulability tests (LL/Hyperbolic/RTA/DBF/GFB), scheduler comparison, or FreeRTOS/Zephyr C code export.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["simulate", "analyze", "compare", "generate_taskset", "export_freertos", "export_zephyr", "export_xml"] },
                    "scheduler": { "type": "string" },
                    "cpus": { "type": "integer" },
                    "duration_ms": { "type": "number" },
                    "n_tasks": { "type": "integer" },
                    "utilization": { "type": "number" }
                },
                "required": ["action"]
            }),
        },
        ToolSpec {
            name: "ui_switch_tab".into(),
            description: "Switch the Brodus UI tab ('schematic', 'pcb', 'pcb3d', 'simulation', 'registers', 'ide', 'saturn', 'rtos', 'manufacturing').".into(),
            parameters: json!({
                "type": "object",
                "properties": { "tab": { "type": "string" } },
                "required": ["tab"]
            }),
        },
    ]
}

#[derive(Debug, Clone)]
enum InternalTurn {
    User(String),
    Assistant {
        text: String,
        tool_calls: Vec<ToolCall>,
    },
    ToolResults(Vec<ToolResult>),
}

#[derive(Debug, Clone)]
pub struct ProviderResponse {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
}

fn build_system_prompt(context_snapshot: &str) -> String {
    format!(
        "You are Brodus AI, an expert embedded systems, electronics, PCB, and SPICE copilot built directly into Brodus (a pure-Rust Proteus + Altium + PlatformIO workbench).\n\
         Current Live App State:\n{context_snapshot}\n\n\
         Capabilities & Rules:\n\
         1. You can control EVERY feature of Brodus via your tools: add/wire components, load demos, run SPICE DC/transient, play/pause/switch MCU in Live 3D PCB, autoroute/DRC, read & write live MCU hardware register bits (which immediately drive 3D LEDs!), scaffold/build/check/test PlatformIO IDE projects, and pull real component/MCU datasheets.\n\
         2. Always call `datasheet_lookup` before guessing pinouts, absolute maximum ratings, or register base addresses.\n\
         3. For electrical calculations, state formulas and units clearly (V, mA, Ohm, uF, MHz).\n\
         4. Execute tool calls directly when the user asks you to perform actions, then summarize what changed concisely."
    )
}

fn build_openai_payload(
    cfg: &AiProviderConfig,
    system_prompt: &str,
    turns: &[InternalTurn],
    tools: &[ToolSpec],
) -> Value {
    let mut messages = vec![json!({ "role": "system", "content": system_prompt })];
    for t in turns {
        match t {
            InternalTurn::User(txt) => messages.push(json!({ "role": "user", "content": txt })),
            InternalTurn::Assistant { text, tool_calls } => {
                if tool_calls.is_empty() {
                    messages.push(json!({ "role": "assistant", "content": text }));
                } else {
                    let tcs: Vec<Value> = tool_calls
                        .iter()
                        .map(|c| {
                            json!({
                                "id": c.id,
                                "type": "function",
                                "function": {
                                    "name": c.name,
                                    "arguments": serde_json::to_string(&c.arguments).unwrap_or_else(|_| "{}".into())
                                }
                            })
                        })
                        .collect();
                    messages.push(json!({
                        "role": "assistant",
                        "content": if text.is_empty() { Value::Null } else { json!(text) },
                        "tool_calls": tcs
                    }));
                }
            }
            InternalTurn::ToolResults(results) => {
                for r in results {
                    messages.push(json!({
                        "role": "tool",
                        "tool_call_id": r.call_id,
                        "content": serde_json::to_string(&r.output).unwrap_or_else(|_| "{}".into())
                    }));
                }
            }
        }
    }
    let tool_defs: Vec<Value> = tools
        .iter()
        .map(|t| {
            json!({
                "type": "function",
                "function": {
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.parameters
                }
            })
        })
        .collect();
    json!({
        "model": cfg.model,
        "temperature": cfg.temperature,
        "max_tokens": cfg.max_tokens,
        "messages": messages,
        "tools": tool_defs
    })
}

fn build_anthropic_payload(
    cfg: &AiProviderConfig,
    system_prompt: &str,
    turns: &[InternalTurn],
    tools: &[ToolSpec],
) -> Value {
    let mut messages = Vec::new();
    for t in turns {
        match t {
            InternalTurn::User(txt) => messages.push(json!({ "role": "user", "content": txt })),
            InternalTurn::Assistant { text, tool_calls } => {
                let mut blocks = Vec::new();
                if !text.is_empty() {
                    blocks.push(json!({ "type": "text", "text": text }));
                }
                for c in tool_calls {
                    blocks.push(json!({
                        "type": "tool_use",
                        "id": c.id,
                        "name": c.name,
                        "input": c.arguments
                    }));
                }
                messages.push(json!({ "role": "assistant", "content": blocks }));
            }
            InternalTurn::ToolResults(results) => {
                let blocks: Vec<Value> = results
                    .iter()
                    .map(|r| {
                        json!({
                            "type": "tool_result",
                            "tool_use_id": r.call_id,
                            "content": serde_json::to_string(&r.output).unwrap_or_else(|_| "{}".into()),
                            "is_error": r.is_error
                        })
                    })
                    .collect();
                messages.push(json!({ "role": "user", "content": blocks }));
            }
        }
    }
    let tool_defs: Vec<Value> = tools
        .iter()
        .map(|t| {
            json!({
                "name": t.name,
                "description": t.description,
                "input_schema": t.parameters
            })
        })
        .collect();
    json!({
        "model": cfg.model,
        "max_tokens": cfg.max_tokens,
        "temperature": cfg.temperature,
        "system": system_prompt,
        "messages": messages,
        "tools": tool_defs
    })
}

fn build_gemini_payload(
    cfg: &AiProviderConfig,
    system_prompt: &str,
    turns: &[InternalTurn],
    tools: &[ToolSpec],
) -> Value {
    let mut contents = Vec::new();
    for t in turns {
        match t {
            InternalTurn::User(txt) => {
                contents.push(json!({ "role": "user", "parts": [{ "text": txt }] }));
            }
            InternalTurn::Assistant { text, tool_calls } => {
                let mut parts = Vec::new();
                if !text.is_empty() {
                    parts.push(json!({ "text": text }));
                }
                for c in tool_calls {
                    parts.push(json!({
                        "functionCall": { "name": c.name, "args": c.arguments }
                    }));
                }
                contents.push(json!({ "role": "model", "parts": parts }));
            }
            InternalTurn::ToolResults(results) => {
                let parts: Vec<Value> = results
                    .iter()
                    .map(|r| {
                        json!({
                            "functionResponse": {
                                "name": r.name,
                                "response": { "result": r.output }
                            }
                        })
                    })
                    .collect();
                contents.push(json!({ "role": "user", "parts": parts }));
            }
        }
    }
    let decls: Vec<Value> = tools
        .iter()
        .map(|t| {
            json!({
                "name": t.name,
                "description": t.description,
                "parameters": t.parameters
            })
        })
        .collect();
    json!({
        "systemInstruction": { "parts": [{ "text": system_prompt }] },
        "contents": contents,
        "tools": [{ "functionDeclarations": decls }],
        "generationConfig": {
            "temperature": cfg.temperature,
            "maxOutputTokens": cfg.max_tokens
        }
    })
}

pub fn parse_openai_response(v: &Value) -> Result<ProviderResponse, String> {
    let msg = v
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .ok_or_else(|| format!("Unexpected OpenAI response: {v}"))?;
    let text = msg
        .get("content")
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .to_string();
    let mut tool_calls = Vec::new();
    if let Some(arr) = msg.get("tool_calls").and_then(|t| t.as_array()) {
        for (i, tc) in arr.iter().enumerate() {
            let id = tc
                .get("id")
                .and_then(|s| s.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("call_{i}"));
            let func = tc.get("function").unwrap_or(&Value::Null);
            let name = func
                .get("name")
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_string();
            let args_val = match func.get("arguments") {
                Some(Value::String(s)) => serde_json::from_str(s).unwrap_or_else(|_| json!({})),
                Some(other) => other.clone(),
                None => json!({}),
            };
            if !name.is_empty() {
                tool_calls.push(ToolCall {
                    id,
                    name,
                    arguments: args_val,
                });
            }
        }
    }
    Ok(ProviderResponse { text, tool_calls })
}

pub fn parse_anthropic_response(v: &Value) -> Result<ProviderResponse, String> {
    let content = v
        .get("content")
        .and_then(|c| c.as_array())
        .ok_or_else(|| format!("Unexpected Anthropic response: {v}"))?;
    let mut text = String::new();
    let mut tool_calls = Vec::new();
    for block in content {
        match block.get("type").and_then(|s| s.as_str()) {
            Some("text") => {
                if let Some(t) = block.get("text").and_then(|s| s.as_str()) {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(t);
                }
            }
            Some("tool_use") => {
                let id = block
                    .get("id")
                    .and_then(|s| s.as_str())
                    .unwrap_or("toolu_0")
                    .to_string();
                let name = block
                    .get("name")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_string();
                let input = block.get("input").cloned().unwrap_or_else(|| json!({}));
                if !name.is_empty() {
                    tool_calls.push(ToolCall {
                        id,
                        name,
                        arguments: input,
                    });
                }
            }
            _ => {}
        }
    }
    Ok(ProviderResponse { text, tool_calls })
}

pub fn parse_gemini_response(v: &Value) -> Result<ProviderResponse, String> {
    let parts = v
        .get("candidates")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("content"))
        .and_then(|c| c.get("parts"))
        .and_then(|p| p.as_array())
        .ok_or_else(|| format!("Unexpected Gemini response: {v}"))?;
    let mut text = String::new();
    let mut tool_calls = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        if let Some(t) = part.get("text").and_then(|s| s.as_str()) {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(t);
        }
        if let Some(fc) = part.get("functionCall") {
            let name = fc
                .get("name")
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_string();
            let args = fc.get("args").cloned().unwrap_or_else(|| json!({}));
            if !name.is_empty() {
                tool_calls.push(ToolCall {
                    id: format!("gem_call_{i}"),
                    name,
                    arguments: args,
                });
            }
        }
    }
    Ok(ProviderResponse { text, tool_calls })
}

fn call_provider(
    agent: &ureq::Agent,
    cfg: &AiProviderConfig,
    system_prompt: &str,
    turns: &[InternalTurn],
    tools: &[ToolSpec],
) -> Result<ProviderResponse, String> {
    let base = cfg.base_url.trim_end_matches('/');
    let (url, body, mut headers): (String, Value, Vec<(String, String)>) = match cfg.protocol {
        WireProtocol::OpenAiCompat => {
            let u = if base.ends_with("/chat/completions") {
                base.to_string()
            } else {
                format!("{base}/chat/completions")
            };
            let mut h = Vec::new();
            if !cfg.api_key.trim().is_empty() {
                h.push(("Authorization".into(), format!("Bearer {}", cfg.api_key.trim())));
            }
            (u, build_openai_payload(cfg, system_prompt, turns, tools), h)
        }
        WireProtocol::AnthropicMessages => {
            let u = if base.ends_with("/messages") {
                base.to_string()
            } else {
                format!("{base}/v1/messages")
            };
            let h = vec![
                ("x-api-key".into(), cfg.api_key.trim().to_string()),
                ("anthropic-version".into(), "2023-06-01".into()),
            ];
            (u, build_anthropic_payload(cfg, system_prompt, turns, tools), h)
        }
        WireProtocol::GoogleGemini => {
            let u = format!(
                "{base}/v1beta/models/{}:generateContent",
                cfg.model.trim()
            );
            let h = vec![("x-goog-api-key".into(), cfg.api_key.trim().to_string())];
            (u, build_gemini_payload(cfg, system_prompt, turns, tools), h)
        }
    };
    for (k, v) in &cfg.extra_headers {
        if !k.trim().is_empty() {
            headers.push((k.clone(), v.clone()));
        }
    }

    let mut req = agent.post(&url).set("Content-Type", "application/json");
    for (k, v) in &headers {
        req = req.set(k, v);
    }
    let resp_json: Value = match req.send_json(body) {
        Ok(resp) => resp
            .into_json()
            .map_err(|e| format!("Invalid JSON from provider: {e}"))?,
        Err(ureq::Error::Status(code, resp)) => {
            let body_txt = resp.into_string().unwrap_or_default();
            return Err(format!("Provider HTTP {code}: {body_txt}"));
        }
        Err(ureq::Error::Transport(t)) => {
            return Err(format!("Network error connecting to {url}: {t}"));
        }
    };

    match cfg.protocol {
        WireProtocol::OpenAiCompat => parse_openai_response(&resp_json),
        WireProtocol::AnthropicMessages => parse_anthropic_response(&resp_json),
        WireProtocol::GoogleGemini => parse_gemini_response(&resp_json),
    }
}

// ============================================================================
// 4. Non-Blocking Background Worker (`mpsc::channel`)
// ============================================================================

#[derive(Debug, Clone)]
pub enum AiCommand {
    SendPrompt {
        user_text: String,
        context_snapshot: String,
    },
    ToolReply(Vec<ToolResult>),
    UpdateConfig(AiProviderConfig),
    ClearHistory,
}

#[derive(Debug, Clone)]
pub enum AiEvent {
    Status(String),
    AssistantText(String),
    RequestTools(Vec<ToolCall>),
    Error(String),
    TurnFinished,
}

pub struct AiWorkerHandle {
    pub tx: Sender<AiCommand>,
    pub rx: Receiver<AiEvent>,
}

impl AiWorkerHandle {
    pub fn spawn(initial_cfg: AiProviderConfig) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<AiCommand>();
        let (ev_tx, ev_rx) = mpsc::channel::<AiEvent>();

        std::thread::spawn(move || {
            let mut cfg = initial_cfg;
            let mut history: Vec<InternalTurn> = Vec::new();
            let tools = brodus_app_tool_specs();
            let mut agent = ureq::AgentBuilder::new()
                .timeout_connect(Duration::from_secs(10))
                .timeout_read(Duration::from_secs(cfg.timeout_secs.max(15)))
                .user_agent("Brodus-EDA/0.8")
                .build();

            while let Ok(cmd) = cmd_rx.recv() {
                match cmd {
                    AiCommand::UpdateConfig(new_cfg) => {
                        cfg = new_cfg;
                        agent = ureq::AgentBuilder::new()
                            .timeout_connect(Duration::from_secs(10))
                            .timeout_read(Duration::from_secs(cfg.timeout_secs.max(15)))
                            .user_agent("Brodus-EDA/0.8")
                            .build();
                    }
                    AiCommand::ClearHistory => {
                        history.clear();
                    }
                    AiCommand::ToolReply(_) => {}
                    AiCommand::SendPrompt {
                        user_text,
                        context_snapshot,
                    } => {
                        if cfg.api_key.trim().is_empty()
                            && !matches!(
                                cfg.preset,
                                ProviderPreset::OllamaLocal | ProviderPreset::Custom
                            )
                        {
                            let _ = ev_tx.send(AiEvent::Error(format!(
                                "No API key configured for {}. Open the Provider / BYOK tab to set your key or switch to Ollama/Custom.",
                                cfg.preset.label()
                            )));
                            let _ = ev_tx.send(AiEvent::TurnFinished);
                            continue;
                        }

                        history.push(InternalTurn::User(user_text));
                        let sys = build_system_prompt(&context_snapshot);

                        for round in 0..8 {
                            let _ = ev_tx.send(AiEvent::Status(format!(
                                "Calling {} ({}) [round {}]...",
                                cfg.preset.label(),
                                cfg.model,
                                round + 1
                            )));
                            match call_provider(&agent, &cfg, &sys, &history, &tools) {
                                Ok(resp) => {
                                    let has_tools = !resp.tool_calls.is_empty();
                                    if !resp.text.trim().is_empty() {
                                        let _ = ev_tx.send(AiEvent::AssistantText(resp.text.clone()));
                                    }
                                    history.push(InternalTurn::Assistant {
                                        text: resp.text,
                                        tool_calls: resp.tool_calls.clone(),
                                    });
                                    if !has_tools {
                                        break;
                                    }
                                    let _ = ev_tx.send(AiEvent::Status(format!(
                                        "Executing {} Brodus app tool(s)...",
                                        resp.tool_calls.len()
                                    )));
                                    let _ = ev_tx.send(AiEvent::RequestTools(resp.tool_calls));
                                    // Wait for UI thread to execute tools on live BrodusApp state
                                    match cmd_rx.recv() {
                                        Ok(AiCommand::ToolReply(results)) => {
                                            history.push(InternalTurn::ToolResults(results));
                                        }
                                        Ok(AiCommand::UpdateConfig(new_cfg)) => {
                                            cfg = new_cfg;
                                            break;
                                        }
                                        _ => break,
                                    }
                                }
                                Err(err) => {
                                    let _ = ev_tx.send(AiEvent::Error(err));
                                    break;
                                }
                            }
                        }
                        let _ = ev_tx.send(AiEvent::TurnFinished);
                    }
                }
            }
        });

        Self {
            tx: cmd_tx,
            rx: ev_rx,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_presets_and_key_masking() {
        let mut cfg = AiProviderConfig::from_preset(ProviderPreset::Anthropic);
        assert_eq!(cfg.protocol, WireProtocol::AnthropicMessages);
        cfg.api_key = "sk-ant-1234567890abcd".into();
        assert_eq!(cfg.masked_api_key(), "sk-a****abcd");

        let gem = AiProviderConfig::from_preset(ProviderPreset::GoogleGemini);
        assert_eq!(gem.protocol, WireProtocol::GoogleGemini);
    }

    #[test]
    fn datasheet_builtin_lookup_and_search() {
        let dm = DatasheetManager::new();
        assert!(dm.all_builtin().len() >= 16);
        let stm = dm.lookup("STM32F407VG", false, None).unwrap();
        assert!(stm.official_url.contains("st.com"));
        assert!(!stm.register_bases.is_empty());

        let mos = dm.search_builtin("mosfet");
        assert!(mos.len() >= 2);
    }

    #[test]
    fn wire_format_parsers_handle_tool_calls() {
        let oai = json!({
            "choices": [{
                "message": {
                    "content": "Checking register",
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": { "name": "reg_list", "arguments": "{\"category\":\"gpio\"}" }
                    }]
                }
            }]
        });
        let r1 = parse_openai_response(&oai).unwrap();
        assert_eq!(r1.tool_calls.len(), 1);
        assert_eq!(r1.tool_calls[0].name, "reg_list");

        let ant = json!({
            "content": [
                { "type": "text", "text": "Reading datasheet" },
                { "type": "tool_use", "id": "toolu_1", "name": "datasheet_lookup", "input": { "part": "NE555" } }
            ]
        });
        let r2 = parse_anthropic_response(&ant).unwrap();
        assert_eq!(r2.tool_calls[0].arguments["part"], "NE555");

        let gem = json!({
            "candidates": [{
                "content": {
                    "parts": [{ "functionCall": { "name": "sim_run_dc", "args": {} } }]
                }
            }]
        });
        let r3 = parse_gemini_response(&gem).unwrap();
        assert_eq!(r3.tool_calls[0].name, "sim_run_dc");
    }
}
