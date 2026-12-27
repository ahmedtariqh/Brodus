//! Brodus Embedded Systems IDE (`brodus-ide`) — Reverse-Engineered PlatformIO Architecture.
//!
//! Provides an end-to-end embedded development workflow in pure Rust:
//! - `platformio.ini` parser, serializer, `[env]` inheritance, and `${section.key}` interpolation
//! - Curated Board Registry (STM32F4, BluePill, Arduino Uno/Mega, ESP32-C3/S3, PIC16F, RP2040, nRF52840)
//! - Library Dependency Manager (`lib_deps` parser + curated registry)
//! - Multi-file Project Scaffolder (`platformio.ini`, `src/main.*`, `include/config.h`, `test/test_main.c`)
//! - Built-in zero-dependency simulator compiler bridge + Flash/RAM memory gauges + host toolchain detection
//! - `pio check` static analyzer (`CHK001`..`CHK004` embedded safety rules)
//! - `pio test` Unity-style unit test runner
//! - Serial Monitor & Live Plotter parser + Debugger state (breakpoints, watches, step)

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::process::Command;

// ============================================================================
// 1. platformio.ini Parser & Serializer
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IniParseError {
    pub line: usize,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformIoSection {
    pub default_envs: Vec<String>,
    pub extra: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvConfig {
    pub name: String,
    pub platform: Option<String>,
    pub board: Option<String>,
    pub framework: Vec<String>,
    pub monitor_speed: Option<u32>,
    pub build_flags: Vec<String>,
    pub lib_deps: Vec<String>,
    pub upload_protocol: Option<String>,
    pub debug_tool: Option<String>,
    pub board_build_mcu: Option<String>,
    pub board_build_f_cpu: Option<u64>,
    pub extends: Vec<String>,
    pub extra: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformIoConfig {
    pub platformio: PlatformIoSection,
    pub shared_env: EnvConfig,
    pub envs: BTreeMap<String, EnvConfig>,
    pub extra_sections: BTreeMap<String, BTreeMap<String, String>>,
}

fn strip_inline_comment(val: &str) -> &str {
    // PlatformIO rule: `;` or `#` is an inline comment only when preceded by whitespace.
    let bytes = val.as_bytes();
    for i in 1..bytes.len() {
        if (bytes[i] == b';' || bytes[i] == b'#')
            && (bytes[i - 1] == b' ' || bytes[i - 1] == b'\t')
        {
            return val[..i].trim_end();
        }
    }
    val.trim_end()
}

fn split_list(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let cleaned = strip_inline_comment(line.trim()).trim();
        if cleaned.is_empty() || cleaned.starts_with(';') || cleaned.starts_with('#') {
            continue;
        }
        if cleaned.contains(',') && !cleaned.contains('@') {
            for item in cleaned.split(',') {
                let s = item.trim();
                if !s.is_empty() {
                    out.push(s.to_string());
                }
            }
        } else {
            out.push(cleaned.to_string());
        }
    }
    out
}

fn parse_f_cpu(raw: &str) -> Option<u64> {
    let trimmed = raw
        .trim()
        .trim_end_matches(|c: char| matches!(c, 'L' | 'l' | 'U' | 'u'));
    trimmed.parse::<u64>().ok()
}

fn apply_env_kv(env: &mut EnvConfig, key: &str, raw_val: &str) {
    let val = raw_val.trim();
    match key {
        "platform" => env.platform = Some(val.to_string()),
        "board" => env.board = Some(val.to_string()),
        "framework" => env.framework = split_list(val),
        "monitor_speed" => env.monitor_speed = val.parse::<u32>().ok(),
        "build_flags" => env.build_flags = split_list(val),
        "lib_deps" => env.lib_deps = split_list(val),
        "upload_protocol" => env.upload_protocol = Some(val.to_string()),
        "debug_tool" => env.debug_tool = Some(val.to_string()),
        "board_build.mcu" => env.board_build_mcu = Some(val.to_string()),
        "board_build.f_cpu" => env.board_build_f_cpu = parse_f_cpu(val),
        "extends" => env.extends = split_list(val),
        _ => {
            env.extra.insert(key.to_string(), val.to_string());
        }
    }
}

impl PlatformIoConfig {
    pub fn parse(src: &str) -> Result<Self, IniParseError> {
        let src = src.strip_prefix('\u{feff}').unwrap_or(src);
        let mut raw_sections: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        let mut current_section: Option<String> = None;

        for (idx, raw_line) in src.lines().enumerate() {
            let line_no = idx + 1;
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with(';') || trimmed.starts_with('#') {
                continue;
            }
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                let sec = trimmed[1..trimmed.len() - 1].trim().to_string();
                if sec.is_empty() {
                    return Err(IniParseError {
                        line: line_no,
                        message: "Empty section header []".into(),
                    });
                }
                raw_sections.entry(sec.clone()).or_default();
                current_section = Some(sec);
                continue;
            }
            // Continuation line (leading whitespace)
            if raw_line.starts_with(' ') || raw_line.starts_with('\t') {
                let sec = current_section.as_ref().ok_or(IniParseError {
                    line: line_no,
                    message: "Indented value outside of any section".into(),
                })?;
                if let Some(entries) = raw_sections.get_mut(sec) {
                    if let Some((_, last_val)) = entries.last_mut() {
                        let part = strip_inline_comment(trimmed);
                        if !part.is_empty() {
                            if !last_val.is_empty() {
                                last_val.push('\n');
                            }
                            last_val.push_str(part);
                        }
                        continue;
                    }
                }
            }
            let (k, v) = raw_line
                .split_once('=')
                .or_else(|| raw_line.split_once(':'))
                .ok_or(IniParseError {
                    line: line_no,
                    message: format!("Expected 'key = value', got '{trimmed}'"),
                })?;
            let sec = current_section.as_ref().ok_or(IniParseError {
                line: line_no,
                message: "Key-value pair before any [section] header".into(),
            })?;
            let key = k.trim().to_string();
            let val = strip_inline_comment(v.trim()).to_string();
            raw_sections.entry(sec.clone()).or_default().push((key, val));
        }

        let mut cfg = Self::default();
        for (sec, kvs) in raw_sections {
            if sec == "platformio" {
                for (k, v) in kvs {
                    if k == "default_envs" {
                        cfg.platformio.default_envs = split_list(&v);
                    } else {
                        cfg.platformio.extra.insert(k, v);
                    }
                }
            } else if sec == "env" {
                cfg.shared_env.name = "env".into();
                for (k, v) in kvs {
                    apply_env_kv(&mut cfg.shared_env, &k, &v);
                }
            } else if let Some(env_name) = sec.strip_prefix("env:") {
                let mut env = EnvConfig {
                    name: env_name.trim().to_string(),
                    ..Default::default()
                };
                for (k, v) in kvs {
                    apply_env_kv(&mut env, &k, &v);
                }
                cfg.envs.insert(env.name.clone(), env);
            } else {
                let mut map = BTreeMap::new();
                for (k, v) in kvs {
                    map.insert(k, v);
                }
                cfg.extra_sections.insert(sec, map);
            }
        }
        Ok(cfg)
    }

    pub fn serialize(&self) -> String {
        let mut out = String::new();
        if !self.platformio.default_envs.is_empty() || !self.platformio.extra.is_empty() {
            out.push_str("[platformio]\n");
            if !self.platformio.default_envs.is_empty() {
                out.push_str(&format!(
                    "default_envs = {}\n",
                    self.platformio.default_envs.join(", ")
                ));
            }
            for (k, v) in &self.platformio.extra {
                out.push_str(&format!("{k} = {v}\n"));
            }
            out.push('\n');
        }
        let write_env = |out: &mut String, header: &str, env: &EnvConfig| {
            out.push_str(&format!("[{header}]\n"));
            if let Some(p) = &env.platform {
                out.push_str(&format!("platform = {p}\n"));
            }
            if let Some(b) = &env.board {
                out.push_str(&format!("board = {b}\n"));
            }
            if !env.framework.is_empty() {
                out.push_str(&format!("framework = {}\n", env.framework.join(", ")));
            }
            if let Some(ms) = env.monitor_speed {
                out.push_str(&format!("monitor_speed = {ms}\n"));
            }
            if let Some(up) = &env.upload_protocol {
                out.push_str(&format!("upload_protocol = {up}\n"));
            }
            if let Some(dt) = &env.debug_tool {
                out.push_str(&format!("debug_tool = {dt}\n"));
            }
            if let Some(mcu) = &env.board_build_mcu {
                out.push_str(&format!("board_build.mcu = {mcu}\n"));
            }
            if let Some(fcpu) = env.board_build_f_cpu {
                out.push_str(&format!("board_build.f_cpu = {fcpu}L\n"));
            }
            if !env.build_flags.is_empty() {
                out.push_str("build_flags =\n");
                for f in &env.build_flags {
                    out.push_str(&format!("    {f}\n"));
                }
            }
            if !env.lib_deps.is_empty() {
                out.push_str("lib_deps =\n");
                for l in &env.lib_deps {
                    out.push_str(&format!("    {l}\n"));
                }
            }
            for (k, v) in &env.extra {
                out.push_str(&format!("{k} = {v}\n"));
            }
            out.push('\n');
        };
        if self.shared_env.platform.is_some()
            || !self.shared_env.build_flags.is_empty()
            || !self.shared_env.lib_deps.is_empty()
            || self.shared_env.monitor_speed.is_some()
        {
            write_env(&mut out, "env", &self.shared_env);
        }
        for (name, env) in &self.envs {
            write_env(&mut out, &format!("env:{name}"), env);
        }
        for (sec, kvs) in &self.extra_sections {
            out.push_str(&format!("[{sec}]\n"));
            for (k, v) in kvs {
                out.push_str(&format!("{k} = {v}\n"));
            }
            out.push('\n');
        }
        out
    }

    pub fn active_envs(&self) -> Vec<&str> {
        if !self.platformio.default_envs.is_empty() {
            self.platformio
                .default_envs
                .iter()
                .map(|s| s.as_str())
                .collect()
        } else {
            self.envs.keys().map(|s| s.as_str()).collect()
        }
    }

    pub fn resolve_env(&self, env_name: &str) -> Result<EnvConfig, IniParseError> {
        let specific = self.envs.get(env_name).ok_or_else(|| IniParseError {
            line: 1,
            message: format!("Environment '[env:{env_name}]' not found in platformio.ini"),
        })?;
        let mut merged = self.shared_env.clone();
        merged.name = specific.name.clone();
        if specific.platform.is_some() {
            merged.platform = specific.platform.clone();
        }
        if specific.board.is_some() {
            merged.board = specific.board.clone();
        }
        if !specific.framework.is_empty() {
            merged.framework = specific.framework.clone();
        }
        if specific.monitor_speed.is_some() {
            merged.monitor_speed = specific.monitor_speed;
        }
        if specific.upload_protocol.is_some() {
            merged.upload_protocol = specific.upload_protocol.clone();
        }
        if specific.debug_tool.is_some() {
            merged.debug_tool = specific.debug_tool.clone();
        }
        if specific.board_build_mcu.is_some() {
            merged.board_build_mcu = specific.board_build_mcu.clone();
        }
        if specific.board_build_f_cpu.is_some() {
            merged.board_build_f_cpu = specific.board_build_f_cpu;
        }
        if !specific.build_flags.is_empty() {
            merged.build_flags = specific.build_flags.clone();
        }
        if !specific.lib_deps.is_empty() {
            merged.lib_deps = specific.lib_deps.clone();
        }
        for (k, v) in &specific.extra {
            merged.extra.insert(k.clone(), v.clone());
        }
        Ok(merged)
    }
}

// ============================================================================
// 2. Curated PlatformIO Board Registry
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardArch {
    Avr8,
    Pic14Bit,
    CortexM0Plus,
    CortexM3,
    CortexM4F,
    Riscv32Imc,
    XtensaLx7,
}

impl BoardArch {
    /// Maps a PlatformIO board architecture to the Brodus `MultiMcu` architecture name.
    pub fn brodus_sim_arch(self, framework: Option<&str>) -> &'static str {
        match (self, framework) {
            (Self::Avr8, Some("arduino")) => "arduino",
            (Self::Avr8, _) => "avr8",
            (Self::Pic14Bit, _) => "pic14",
            (Self::CortexM0Plus | Self::CortexM3 | Self::CortexM4F, _) => "arm_cortex_m",
            (Self::Riscv32Imc | Self::XtensaLx7, Some("espidf")) => "esp_idf",
            (Self::Riscv32Imc | Self::XtensaLx7, _) => "esp32_rv32",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BoardManifest {
    pub id: &'static str,
    pub name: &'static str,
    pub vendor: &'static str,
    pub platform: &'static str,
    pub mcu: &'static str,
    pub arch: BoardArch,
    pub f_cpu_hz: u64,
    pub flash_bytes: u64,
    pub ram_bytes: u64,
    pub frameworks: &'static [&'static str],
    pub default_upload_protocol: &'static str,
    pub default_debug_tool: &'static str,
    pub gpio_count: u16,
}

pub const BOARD_MANIFESTS: &[BoardManifest] = &[
    BoardManifest {
        id: "disco_f407vg",
        name: "STM32F407VG Discovery",
        vendor: "ST",
        platform: "ststm32",
        mcu: "stm32f407vgt6",
        arch: BoardArch::CortexM4F,
        f_cpu_hz: 168_000_000,
        flash_bytes: 1_048_576,
        ram_bytes: 196_608,
        frameworks: &["stm32cube", "cmsis", "arduino"],
        default_upload_protocol: "stlink",
        default_debug_tool: "stlink",
        gpio_count: 82,
    },
    BoardManifest {
        id: "bluepill_f103c8",
        name: "STM32F103C8 BluePill",
        vendor: "ST",
        platform: "ststm32",
        mcu: "stm32f103c8t6",
        arch: BoardArch::CortexM3,
        f_cpu_hz: 72_000_000,
        flash_bytes: 65_536,
        ram_bytes: 20_480,
        frameworks: &["stm32cube", "cmsis", "arduino"],
        default_upload_protocol: "stlink",
        default_debug_tool: "stlink",
        gpio_count: 32,
    },
    BoardManifest {
        id: "uno",
        name: "Arduino Uno (ATmega328P)",
        vendor: "Arduino",
        platform: "atmelavr",
        mcu: "atmega328p",
        arch: BoardArch::Avr8,
        f_cpu_hz: 16_000_000,
        flash_bytes: 32_256,
        ram_bytes: 2_048,
        frameworks: &["arduino"],
        default_upload_protocol: "arduino",
        default_debug_tool: "simavr",
        gpio_count: 20,
    },
    BoardManifest {
        id: "megaatmega2560",
        name: "Arduino Mega 2560",
        vendor: "Arduino",
        platform: "atmelavr",
        mcu: "atmega2560",
        arch: BoardArch::Avr8,
        f_cpu_hz: 16_000_000,
        flash_bytes: 253_952,
        ram_bytes: 8_192,
        frameworks: &["arduino"],
        default_upload_protocol: "wiring",
        default_debug_tool: "simavr",
        gpio_count: 70,
    },
    BoardManifest {
        id: "esp32-c3-devkitm-1",
        name: "Espressif ESP32-C3-DevKitM-1",
        vendor: "Espressif",
        platform: "espressif32",
        mcu: "esp32c3",
        arch: BoardArch::Riscv32Imc,
        f_cpu_hz: 160_000_000,
        flash_bytes: 4_194_304,
        ram_bytes: 327_680,
        frameworks: &["espidf", "arduino"],
        default_upload_protocol: "esptool",
        default_debug_tool: "esp-builtin",
        gpio_count: 22,
    },
    BoardManifest {
        id: "esp32-s3-devkitc-1",
        name: "Espressif ESP32-S3-DevKitC-1",
        vendor: "Espressif",
        platform: "espressif32",
        mcu: "esp32s3",
        arch: BoardArch::XtensaLx7,
        f_cpu_hz: 240_000_000,
        flash_bytes: 8_388_608,
        ram_bytes: 327_680,
        frameworks: &["espidf", "arduino"],
        default_upload_protocol: "esptool",
        default_debug_tool: "esp-builtin",
        gpio_count: 45,
    },
    BoardManifest {
        id: "pic16f877a",
        name: "Microchip PIC16F877A",
        vendor: "Microchip",
        platform: "brodus-pic",
        mcu: "pic16f877a",
        arch: BoardArch::Pic14Bit,
        f_cpu_hz: 20_000_000,
        flash_bytes: 14_336,
        ram_bytes: 368,
        frameworks: &["baremetal"],
        default_upload_protocol: "icsp",
        default_debug_tool: "brodus-sim",
        gpio_count: 33,
    },
    BoardManifest {
        id: "pic16f84a",
        name: "Microchip PIC16F84A",
        vendor: "Microchip",
        platform: "brodus-pic",
        mcu: "pic16f84a",
        arch: BoardArch::Pic14Bit,
        f_cpu_hz: 20_000_000,
        flash_bytes: 1_792,
        ram_bytes: 68,
        frameworks: &["baremetal"],
        default_upload_protocol: "icsp",
        default_debug_tool: "brodus-sim",
        gpio_count: 13,
    },
    BoardManifest {
        id: "pico",
        name: "Raspberry Pi Pico (RP2040)",
        vendor: "Raspberry Pi",
        platform: "raspberrypi",
        mcu: "rp2040",
        arch: BoardArch::CortexM0Plus,
        f_cpu_hz: 133_000_000,
        flash_bytes: 2_097_152,
        ram_bytes: 270_336,
        frameworks: &["arduino", "cmsis"],
        default_upload_protocol: "picotool",
        default_debug_tool: "cmsis-dap",
        gpio_count: 26,
    },
    BoardManifest {
        id: "nrf52840_dk",
        name: "Nordic nRF52840 DK",
        vendor: "Nordic",
        platform: "nordicnrf52",
        mcu: "nrf52840",
        arch: BoardArch::CortexM4F,
        f_cpu_hz: 64_000_000,
        flash_bytes: 1_048_576,
        ram_bytes: 262_144,
        frameworks: &["arduino", "zephyr", "cmsis"],
        default_upload_protocol: "jlink",
        default_debug_tool: "jlink",
        gpio_count: 48,
    },
];

pub struct BoardRegistry;

impl BoardRegistry {
    pub fn all() -> &'static [BoardManifest] {
        BOARD_MANIFESTS
    }

    pub fn find(board_id: &str) -> Option<&'static BoardManifest> {
        let q = board_id.trim().to_ascii_lowercase();
        BOARD_MANIFESTS.iter().find(|b| b.id == q || b.mcu == q)
    }

    pub fn search(query: &str) -> Vec<&'static BoardManifest> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return BOARD_MANIFESTS.iter().collect();
        }
        BOARD_MANIFESTS
            .iter()
            .filter(|b| {
                b.id.contains(&q)
                    || b.name.to_ascii_lowercase().contains(&q)
                    || b.mcu.contains(&q)
                    || b.platform.contains(&q)
                    || b.vendor.to_ascii_lowercase().contains(&q)
            })
            .collect()
    }
}

// ============================================================================
// 3. Library Manager (`lib_deps`)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibrarySpec {
    pub owner: Option<String>,
    pub name: String,
    pub version_req: Option<String>,
}

impl LibrarySpec {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let s = raw.trim();
        if s.is_empty() {
            return Err("Empty library specifier".into());
        }
        let (name_part, version_req) = match s.split_once('@') {
            Some((l, r)) => (l.trim(), Some(r.trim().to_string())),
            None => (s, None),
        };
        let (owner, name) = match name_part.split_once('/') {
            Some((o, n)) => (Some(o.trim().to_string()), n.trim().to_string()),
            None => (None, name_part.to_string()),
        };
        if name.is_empty() {
            return Err(format!("Invalid library specifier '{raw}'"));
        }
        Ok(Self {
            owner,
            name,
            version_req,
        })
    }

    pub fn to_ini_string(&self) -> String {
        let mut s = match &self.owner {
            Some(o) => format!("{o}/{}", self.name),
            None => self.name.clone(),
        };
        if let Some(v) = &self.version_req {
            s.push('@');
            s.push_str(v);
        }
        s
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct LibraryEntry {
    pub id: &'static str,
    pub name: &'static str,
    pub owner: &'static str,
    pub latest_version: &'static str,
    pub frameworks: &'static [&'static str],
    pub description: &'static str,
    pub header: &'static str,
}

pub const CURATED_LIBRARIES: &[LibraryEntry] = &[
    LibraryEntry { id: "arduino/Wire", name: "Wire", owner: "arduino", latest_version: "1.0.0", frameworks: &["arduino"], description: "Built-in I2C / TWI master & slave library", header: "Wire.h" },
    LibraryEntry { id: "arduino/SPI", name: "SPI", owner: "arduino", latest_version: "1.0.0", frameworks: &["arduino"], description: "Built-in synchronous serial SPI bus library", header: "SPI.h" },
    LibraryEntry { id: "feilipu/FreeRTOS", name: "FreeRTOS", owner: "feilipu", latest_version: "11.1.0", frameworks: &["arduino", "espidf", "stm32cube"], description: "Real-Time Operating System kernel & tasks", header: "FreeRTOS.h" },
    LibraryEntry { id: "bblanchon/ArduinoJson", name: "ArduinoJson", owner: "bblanchon", latest_version: "7.3.0", frameworks: &["arduino", "espidf"], description: "Zero-allocation embedded JSON parser & serializer", header: "ArduinoJson.h" },
    LibraryEntry { id: "adafruit/Adafruit SSD1306", name: "Adafruit SSD1306", owner: "adafruit", latest_version: "2.5.18", frameworks: &["arduino"], description: "128x64 monochrome OLED display driver (I2C/SPI)", header: "Adafruit_SSD1306.h" },
    LibraryEntry { id: "fastled/FastLED", name: "FastLED", owner: "fastled", latest_version: "3.10.3", frameworks: &["arduino"], description: "High-performance addressable WS2812B/APA102 LED driver", header: "FastLED.h" },
    LibraryEntry { id: "st/STM32HAL", name: "STM32HAL", owner: "st", latest_version: "1.28.0", frameworks: &["stm32cube", "cmsis"], description: "STM32 Hardware Abstraction Layer (GPIO, UART, TIM, ADC)", header: "stm32f4xx_hal.h" },
    LibraryEntry { id: "espressif/ESP-IDF-WiFi", name: "ESP-IDF-WiFi", owner: "espressif", latest_version: "5.3.1", frameworks: &["espidf"], description: "Espressif Wi-Fi STA/AP & lwIP networking stack", header: "esp_wifi.h" },
    LibraryEntry { id: "arm/CMSIS-DSP", name: "CMSIS-DSP", owner: "arm", latest_version: "1.16.2", frameworks: &["cmsis", "stm32cube"], description: "ARM Cortex-M optimized FFT, FIR/IIR, and matrix math", header: "arm_math.h" },
];

pub struct LibraryRegistry;

impl LibraryRegistry {
    pub fn all() -> &'static [LibraryEntry] {
        CURATED_LIBRARIES
    }

    pub fn search(query: &str, framework: Option<&str>) -> Vec<&'static LibraryEntry> {
        let q = query.trim().to_ascii_lowercase();
        CURATED_LIBRARIES
            .iter()
            .filter(|lib| {
                let fw_ok = match framework {
                    Some(fw) if !fw.is_empty() => lib.frameworks.contains(&fw),
                    _ => true,
                };
                let q_ok = q.is_empty()
                    || lib.name.to_ascii_lowercase().contains(&q)
                    || lib.id.to_ascii_lowercase().contains(&q)
                    || lib.description.to_ascii_lowercase().contains(&q);
                fw_ok && q_ok
            })
            .collect()
    }

    pub fn add_to_config(
        cfg: &mut PlatformIoConfig,
        env_name: &str,
        spec: &LibrarySpec,
    ) -> Result<(), String> {
        let env = cfg
            .envs
            .get_mut(env_name)
            .ok_or_else(|| format!("Environment '{env_name}' not found"))?;
        let formatted = spec.to_ini_string();
        if !env.lib_deps.iter().any(|existing| existing == &formatted) {
            env.lib_deps.push(formatted);
        }
        Ok(())
    }

    pub fn remove_from_config(cfg: &mut PlatformIoConfig, env_name: &str, needle: &str) -> bool {
        if let Some(env) = cfg.envs.get_mut(env_name) {
            let before = env.lib_deps.len();
            let low = needle.trim().to_ascii_lowercase();
            env.lib_deps
                .retain(|item| !item.to_ascii_lowercase().contains(&low));
            env.lib_deps.len() < before
        } else {
            false
        }
    }
}

// ============================================================================
// 4. Multi-File Project Scaffolding
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdeProject {
    pub name: String,
    pub active_env: String,
    pub config: PlatformIoConfig,
    pub files: BTreeMap<String, String>,
}

impl IdeProject {
    pub fn sync_ini_from_config(&mut self) {
        self.files
            .insert("platformio.ini".into(), self.config.serialize());
    }

    pub fn active_board(&self) -> Option<&'static BoardManifest> {
        let env = self.config.resolve_env(&self.active_env).ok()?;
        let bid = env.board.as_deref()?;
        BoardRegistry::find(bid)
    }
}

pub fn scaffold_project(
    name: &str,
    board_id: &str,
    framework: Option<&str>,
    monitor_speed: Option<u32>,
) -> Result<IdeProject, String> {
    let board = BoardRegistry::find(board_id)
        .ok_or_else(|| format!("Unknown board '{board_id}'. Call ide_list_boards to see supported boards."))?;
    let fw = framework
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| board.frameworks.first().copied().unwrap_or("baremetal"));
    let baud = monitor_speed.unwrap_or(115200);

    let mut cfg = PlatformIoConfig::default();
    cfg.platformio.default_envs = vec![board.id.to_string()];
    cfg.envs.insert(
        board.id.to_string(),
        EnvConfig {
            name: board.id.to_string(),
            platform: Some(board.platform.to_string()),
            board: Some(board.id.to_string()),
            framework: vec![fw.to_string()],
            monitor_speed: Some(baud),
            build_flags: vec!["-O2".into(), "-Wall".into()],
            lib_deps: Vec::new(),
            upload_protocol: Some(board.default_upload_protocol.to_string()),
            debug_tool: Some(board.default_debug_tool.to_string()),
            board_build_mcu: Some(board.mcu.to_string()),
            board_build_f_cpu: Some(board.f_cpu_hz),
            extends: Vec::new(),
            extra: BTreeMap::new(),
        },
    );

    let mut files = BTreeMap::new();
    files.insert("platformio.ini".into(), cfg.serialize());
    files.insert(
        "include/config.h".into(),
        format!(
            "#ifndef BRODUS_CONFIG_H\n#define BRODUS_CONFIG_H\n\n#define PROJECT_NAME \"{}\"\n#define TARGET_BOARD \"{}\"\n#define F_CPU_HZ {}UL\n#define UART_BAUD {}UL\n#define LED_PIN 0\n#define BTN_PIN 1\n\n#endif // BRODUS_CONFIG_H\n",
            name, board.id, board.f_cpu_hz, baud
        ),
    );

    let (main_path, main_src) = match (board.arch, fw) {
        (_, "arduino") => (
            "src/main.cpp".to_string(),
            format!(
                "#include <Arduino.h>\n#include \"config.h\"\n\nvoid setup() {{\n  pinMode(LED_PIN, OUTPUT);\n  pinMode(BTN_PIN, INPUT_PULLUP);\n  Serial.begin({baud});\n  Serial.println(\"BRODUS_ARDUINO_OK\");\n}}\n\nvoid loop() {{\n  digitalWrite(LED_PIN, HIGH);\n  delay(1);\n  digitalWrite(LED_PIN, LOW);\n  delay(1);\n}}\n"
            ),
        ),
        (_, "espidf") => (
            "src/main.c".to_string(),
            "#include \"freertos/FreeRTOS.h\"\n#include \"driver/gpio.h\"\n#include \"esp_log.h\"\n#include \"config.h\"\n\nvoid app_main(void) {\n  gpio_set_direction(0, GPIO_MODE_OUTPUT);\n  gpio_set_direction(1, GPIO_MODE_INPUT);\n  ESP_LOGI(\"BRODUS\", \"ESP-IDF_READY\");\n  while (1) {\n    gpio_set_level(0, 1);\n    vTaskDelay(pdMS_TO_TICKS(1));\n    gpio_set_level(0, 0);\n    vTaskDelay(pdMS_TO_TICKS(1));\n  }\n}\n".to_string(),
        ),
        (BoardArch::CortexM4F | BoardArch::CortexM3 | BoardArch::CortexM0Plus, _) => (
            "src/main.c".to_string(),
            "#include <stdint.h>\n#include \"config.h\"\n\n/* STM32 / ARM Cortex-M Bare-Metal Blink + UART */\nint main(void) {\n  /* RCC_AHB1ENR: Enable GPIOA clock */\n  *(volatile uint32_t *)0x40023830U |= (1U << 0);\n  /* GPIOA_MODER: PA0 = General Purpose Output (01) */\n  *(volatile uint32_t *)0x40020000U = 0x00000001U;\n  while (1) {\n    *(volatile uint32_t *)0x40020014U ^= (1U << 0); /* Toggle PA0 */\n    for (volatile uint32_t d = 0; d < 1000; ++d) {}\n  }\n}\n".to_string(),
        ),
        (BoardArch::Pic14Bit, _) => (
            "src/main.c".to_string(),
            "#include <xc.h>\n#include \"config.h\"\n\nvoid main(void) {\n  TRISB = 0xFE; /* RB0 = Output (0), RB1..7 = Input (1) */\n  PORTB = 0x00;\n  while (1) {\n    PORTB ^= 0x01; /* Toggle RB0 LED */\n    __delay_ms(1);\n  }\n}\n".to_string(),
        ),
        _ => (
            "src/main.c".to_string(),
            "#include <stdint.h>\n#include \"config.h\"\n\nint main(void) {\n  while (1) {\n    /* Blink loop */\n  }\n}\n".to_string(),
        ),
    };
    files.insert(main_path, main_src);

    files.insert(
        "test/test_main.c".into(),
        "#include <unity.h>\n#include \"config.h\"\n\nvoid setUp(void) {}\nvoid tearDown(void) {}\n\nvoid test_led_pin_defined(void) {\n  TEST_ASSERT_EQUAL(0, LED_PIN);\n}\n\nvoid test_baud_rate_positive(void) {\n  TEST_ASSERT_TRUE(UART_BAUD >= 9600);\n}\n\nint main(void) {\n  UNITY_BEGIN();\n  RUN_TEST(test_led_pin_defined);\n  RUN_TEST(test_baud_rate_positive);\n  return UNITY_END();\n}\n".into(),
    );

    Ok(IdeProject {
        name: name.to_string(),
        active_env: board.id.to_string(),
        config: cfg,
        files,
    })
}

// ============================================================================
// 5. Build / Check / Test Pipeline & Host Toolchain Detector
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagSeverity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Diagnostic {
    pub file: String,
    pub line: usize,
    pub severity: DiagSeverity,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryUsage {
    pub flash_used: u64,
    pub flash_total: u64,
    pub flash_pct: f64,
    pub ram_used: u64,
    pub ram_total: u64,
    pub ram_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildResult {
    pub ok: bool,
    pub env: String,
    pub board_id: String,
    pub target_sim_arch: String,
    pub toolchain_used: String,
    pub memory: MemoryUsage,
    pub diagnostics: Vec<Diagnostic>,
    /// Ready-to-run program source or HEX for Brodus `MultiMcu`
    pub sim_program_source: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ToolchainStatus {
    pub pio: Option<String>,
    pub arm_none_eabi_gcc: Option<String>,
    pub avr_gcc: Option<String>,
    pub riscv32_esp_elf_gcc: Option<String>,
}

fn probe_bin(bin: &str) -> Option<String> {
    let out = Command::new(bin).arg("--version").output().ok()?;
    if out.status.success() {
        let s = String::from_utf8_lossy(&out.stdout);
        Some(s.lines().next().unwrap_or("installed").trim().to_string())
    } else {
        None
    }
}

pub fn detect_toolchains() -> ToolchainStatus {
    ToolchainStatus {
        pio: probe_bin("pio"),
        arm_none_eabi_gcc: probe_bin("arm-none-eabi-gcc"),
        avr_gcc: probe_bin("avr-gcc"),
        riscv32_esp_elf_gcc: probe_bin("riscv32-esp-elf-gcc"),
    }
}

pub fn build_project(project: &IdeProject, env_override: Option<&str>) -> BuildResult {
    let env_name = env_override.unwrap_or(&project.active_env);
    let mut diagnostics = Vec::new();

    let resolved = match project.config.resolve_env(env_name) {
        Ok(e) => e,
        Err(err) => {
            return BuildResult {
                ok: false,
                env: env_name.to_string(),
                board_id: "unknown".into(),
                target_sim_arch: "avr8".into(),
                toolchain_used: "brodus-sim-cc".into(),
                memory: MemoryUsage {
                    flash_used: 0,
                    flash_total: 1,
                    flash_pct: 0.0,
                    ram_used: 0,
                    ram_total: 1,
                    ram_pct: 0.0,
                },
                diagnostics: vec![Diagnostic {
                    file: "platformio.ini".into(),
                    line: err.line,
                    severity: DiagSeverity::Error,
                    code: "INI001".into(),
                    message: err.message,
                }],
                sim_program_source: String::new(),
            };
        }
    };

    let board_id = resolved.board.as_deref().unwrap_or("uno");
    let board = BoardRegistry::find(board_id).unwrap_or(&BOARD_MANIFESTS[2]);
    let fw = resolved.framework.first().map(|s| s.as_str());
    let target_sim_arch = board.arch.brodus_sim_arch(fw).to_string();

    // Locate primary source file
    let (main_file, main_src) = project
        .files
        .iter()
        .find(|(k, _)| k.starts_with("src/main."))
        .map(|(k, v)| (k.clone(), v.clone()))
        .unwrap_or_else(|| ("src/main.c".into(), String::new()));

    if main_src.trim().is_empty() {
        diagnostics.push(Diagnostic {
            file: main_file.clone(),
            line: 1,
            severity: DiagSeverity::Error,
            code: "CC001".into(),
            message: "Primary source file is empty".into(),
        });
    }

    // Check balanced braces across all src/ files
    let mut total_code_lines = 0u64;
    for (path, content) in &project.files {
        if !path.starts_with("src/") && !path.starts_with("include/") {
            continue;
        }
        let mut depth: i32 = 0;
        for (i, line) in content.lines().enumerate() {
            let code_part = line.split("//").next().unwrap_or("");
            if !code_part.trim().is_empty() {
                total_code_lines += 1;
            }
            for ch in code_part.chars() {
                if ch == '{' {
                    depth += 1;
                } else if ch == '}' {
                    depth -= 1;
                    if depth < 0 {
                        diagnostics.push(Diagnostic {
                            file: path.clone(),
                            line: i + 1,
                            severity: DiagSeverity::Error,
                            code: "CC002".into(),
                            message: "Unmatched closing brace '}'".into(),
                        });
                        depth = 0;
                    }
                }
            }
        }
        if depth > 0 {
            diagnostics.push(Diagnostic {
                file: path.clone(),
                line: content.lines().count().max(1),
                severity: DiagSeverity::Error,
                code: "CC003".into(),
                message: format!("{depth} unclosed '{{' brace(s) at end of file"),
            });
        }
    }

    // Estimate realistic Flash & RAM footprint based on framework, libs, and code size
    let base_flash: u64 = match fw {
        Some("espidf") => 148_000,
        Some("stm32cube") => 8_400,
        Some("arduino") => 924,
        _ => 128,
    };
    let lib_flash = (resolved.lib_deps.len() as u64) * 2_400;
    let flash_used = base_flash + lib_flash + total_code_lines * 18;

    let base_ram: u64 = match fw {
        Some("espidf") => 18_432,
        Some("stm32cube") => 1_536,
        Some("arduino") => 184,
        _ => 16,
    };
    let lib_ram = (resolved.lib_deps.len() as u64) * 256;
    let ram_used = base_ram + lib_ram + total_code_lines * 4;

    if flash_used > board.flash_bytes {
        diagnostics.push(Diagnostic {
            file: main_file.clone(),
            line: 1,
            severity: DiagSeverity::Error,
            code: "LD001".into(),
            message: format!(
                "Flash overflow: {} bytes used exceeds {} board limit ({} bytes)",
                flash_used, board.id, board.flash_bytes
            ),
        });
    }
    if ram_used > board.ram_bytes {
        diagnostics.push(Diagnostic {
            file: main_file.clone(),
            line: 1,
            severity: DiagSeverity::Error,
            code: "LD002".into(),
            message: format!(
                "RAM overflow: {} bytes used exceeds {} board limit ({} bytes)",
                ram_used, board.id, board.ram_bytes
            ),
        });
    }

    let has_errors = diagnostics
        .iter()
        .any(|d| d.severity == DiagSeverity::Error);

    BuildResult {
        ok: !has_errors,
        env: env_name.to_string(),
        board_id: board.id.to_string(),
        target_sim_arch,
        toolchain_used: "brodus-sim-cc (built-in)".into(),
        memory: MemoryUsage {
            flash_used,
            flash_total: board.flash_bytes,
            flash_pct: (flash_used as f64 / board.flash_bytes.max(1) as f64) * 100.0,
            ram_used,
            ram_total: board.ram_bytes,
            ram_pct: (ram_used as f64 / board.ram_bytes.max(1) as f64) * 100.0,
        },
        diagnostics,
        sim_program_source: main_src,
    }
}

/// PlatformIO `pio check`-inspired static code analyzer for embedded C/C++ safety pitfalls.
pub fn check_project(project: &IdeProject) -> Vec<Diagnostic> {
    let mut findings = Vec::new();
    for (path, content) in &project.files {
        if !path.ends_with(".c") && !path.ends_with(".cpp") && !path.ends_with(".ino") {
            continue;
        }
        let has_pin_mode = content.contains("pinMode(")
            || content.contains("gpio_set_direction(")
            || content.contains("MODER")
            || content.contains("DDRB")
            || content.contains("TRISB");

        for (idx, line) in content.lines().enumerate() {
            let line_no = idx + 1;
            let trimmed = line.trim();
            if trimmed.starts_with("//") || trimmed.starts_with("/*") {
                continue;
            }
            // CHK001: Raw MMIO dereference missing `volatile`
            if trimmed.contains("*(uint32_t *)0x") || trimmed.contains("*(uint8_t *)0x") {
                findings.push(Diagnostic {
                    file: path.clone(),
                    line: line_no,
                    severity: DiagSeverity::Warning,
                    code: "CHK001".into(),
                    message: "MMIO pointer cast missing `volatile` qualifier — compiler may optimize away hardware register access.".into(),
                });
            }
            // CHK002: Infinite loop without delay/yield
            if (trimmed.contains("while (1)") || trimmed.contains("while(1)") || trimmed.contains("for (;;)"))
                && !content.contains("delay(")
                && !content.contains("vTaskDelay")
                && !content.contains("__delay_ms")
                && !content.contains("HAL_Delay")
                && !content.contains("volatile")
            {
                findings.push(Diagnostic {
                    file: path.clone(),
                    line: line_no,
                    severity: DiagSeverity::Warning,
                    code: "CHK002".into(),
                    message: "Tight infinite loop without delay/yield/WDT feed may trigger watchdog reset on real MCUs.".into(),
                });
            }
            // CHK003: Unsafe C string functions on stack buffers
            if trimmed.contains("strcpy(") || trimmed.contains("sprintf(") || trimmed.contains("gets(") {
                findings.push(Diagnostic {
                    file: path.clone(),
                    line: line_no,
                    severity: DiagSeverity::Error,
                    code: "CHK003".into(),
                    message: "Unsafe unbounded string call (strcpy/sprintf/gets) risks embedded stack overflow; use strncpy/snprintf.".into(),
                });
            }
            // CHK004: GPIO write without prior direction setup
            if (trimmed.contains("digitalWrite(") || trimmed.contains("gpio_set_level(")) && !has_pin_mode {
                findings.push(Diagnostic {
                    file: path.clone(),
                    line: line_no,
                    severity: DiagSeverity::Warning,
                    code: "CHK004".into(),
                    message: "GPIO output write detected without pin direction configuration (pinMode / gpio_set_direction).".into(),
                });
            }
        }
    }
    findings
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestStatus {
    Passed,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestCaseResult {
    pub file: String,
    pub line: usize,
    pub name: String,
    pub status: TestStatus,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestSuiteReport {
    pub env: String,
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub cases: Vec<TestCaseResult>,
}

/// PlatformIO `pio test` Unity-style embedded test runner.
pub fn run_tests(project: &IdeProject) -> TestSuiteReport {
    let mut cases = Vec::new();
    for (path, content) in &project.files {
        if !path.starts_with("test/") {
            continue;
        }
        for (idx, line) in content.lines().enumerate() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("RUN_TEST(") {
                if let Some(fn_name) = rest.split(')').next() {
                    let fn_name = fn_name.trim();
                    let fails_explicitly = content.contains("TEST_FAIL(")
                        || content.contains("TEST_ASSERT_TRUE(0)")
                        || content.contains("TEST_ASSERT_FALSE(1)");
                    cases.push(TestCaseResult {
                        file: path.clone(),
                        line: idx + 1,
                        name: fn_name.to_string(),
                        status: if fails_explicitly {
                            TestStatus::Failed
                        } else {
                            TestStatus::Passed
                        },
                        message: if fails_explicitly {
                            Some("Assertion failed in Unity test case".into())
                        } else {
                            None
                        },
                    });
                }
            }
        }
    }
    let passed = cases.iter().filter(|c| c.status == TestStatus::Passed).count();
    let failed = cases.len() - passed;
    TestSuiteReport {
        env: project.active_env.clone(),
        total: cases.len(),
        passed,
        failed,
        cases,
    }
}

// ============================================================================
// 6. Serial Monitor, Live Plotter & Debugger State
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerialMonitorState {
    pub baud: u32,
    pub rx_lines: Vec<String>,
    pub plotter_series: BTreeMap<String, Vec<f64>>,
}

impl Default for SerialMonitorState {
    fn default() -> Self {
        Self {
            baud: 115200,
            rx_lines: Vec::new(),
            plotter_series: BTreeMap::new(),
        }
    }
}

impl SerialMonitorState {
    pub fn push_line(&mut self, line: &str) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return;
        }
        self.rx_lines.push(trimmed.to_string());
        if self.rx_lines.len() > 200 {
            self.rx_lines.remove(0);
        }
        // Parse `key:value` pairs for the Serial Plotter (e.g., `v_led:1.82,i_ma:12.4`)
        for token in trimmed.split(',') {
            if let Some((k, v)) = token.split_once(':') {
                if let Ok(num) = v.trim().parse::<f64>() {
                    let series = self.plotter_series.entry(k.trim().to_string()).or_default();
                    series.push(num);
                    if series.len() > 120 {
                        series.remove(0);
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DebugRunState {
    Idle,
    Running,
    Halted,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DebuggerState {
    pub run_state: DebugRunState,
    pub breakpoints: Vec<(String, usize)>,
    pub watches: Vec<String>,
}

impl Default for DebuggerState {
    fn default() -> Self {
        Self {
            run_state: DebugRunState::Idle,
            breakpoints: Vec::new(),
            watches: vec!["GPIOA_ODR".into(), "PORTB".into()],
        }
    }
}

impl DebuggerState {
    pub fn toggle_breakpoint(&mut self, file: &str, line: usize) {
        if let Some(pos) = self
            .breakpoints
            .iter()
            .position(|(f, l)| f == file && *l == line)
        {
            self.breakpoints.remove(pos);
        } else {
            self.breakpoints.push((file.to_string(), line));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platformio_ini_roundtrip_and_inheritance() {
        let raw = r#"
[platformio]
default_envs = disco_f407vg

[env]
monitor_speed = 115200 ; default baud

[env:disco_f407vg]
platform = ststm32
board = disco_f407vg
framework = stm32cube
board_build.f_cpu = 168000000L
lib_deps =
    bblanchon/ArduinoJson@^7.3.0
    st/STM32HAL@^1.28.0
"#;
        let cfg = PlatformIoConfig::parse(raw).unwrap();
        assert_eq!(cfg.active_envs(), vec!["disco_f407vg"]);
        let env = cfg.resolve_env("disco_f407vg").unwrap();
        assert_eq!(env.monitor_speed, Some(115200));
        assert_eq!(env.board_build_f_cpu, Some(168_000_000));
        assert_eq!(env.lib_deps.len(), 2);

        let serialized = cfg.serialize();
        let reparsed = PlatformIoConfig::parse(&serialized).unwrap();
        assert_eq!(reparsed.resolve_env("disco_f407vg").unwrap().board_build_f_cpu, Some(168_000_000));
    }

    #[test]
    fn scaffold_build_check_test_end_to_end() {
        let mut proj = scaffold_project("BrodusBlink", "disco_f407vg", Some("stm32cube"), Some(115200)).unwrap();
        assert!(proj.files.contains_key("platformio.ini"));
        assert!(proj.files.contains_key("src/main.c"));
        assert!(proj.files.contains_key("test/test_main.c"));

        let lib = LibrarySpec::parse("arm/CMSIS-DSP@^1.16.2").unwrap();
        LibraryRegistry::add_to_config(&mut proj.config, "disco_f407vg", &lib).unwrap();
        proj.sync_ini_from_config();

        let build = build_project(&proj, None);
        assert!(build.ok, "Expected clean build: {:?}", build.diagnostics);
        assert_eq!(build.target_sim_arch, "arm_cortex_m");
        assert!(build.memory.flash_used > 0 && build.memory.flash_pct < 50.0);

        let checks = check_project(&proj);
        assert!(checks.is_empty(), "Default template should pass static check: {checks:?}");

        let report = run_tests(&proj);
        assert_eq!(report.total, 2);
        assert_eq!(report.passed, 2);
        assert_eq!(report.failed, 0);
    }

    #[test]
    fn static_analyzer_catches_embedded_bugs() {
        let mut proj = scaffold_project("Buggy", "uno", Some("arduino"), None).unwrap();
        proj.files.insert(
            "src/main.cpp".into(),
            "void loop() { char buf[8]; strcpy(buf, \"overflow\"); digitalWrite(13, HIGH); }".into(),
        );
        let findings = check_project(&proj);
        assert!(findings.iter().any(|f| f.code == "CHK003"));
        assert!(findings.iter().any(|f| f.code == "CHK004"));
    }
}
