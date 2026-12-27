//! Brodus v0.8.0 Interactive UI Panels:
//! 1. Animated Register Configuration Panel (ARM/AVR/PIC/ESP32 live bit-level control & C codegen)
//! 2. PlatformIO-style Embedded Systems IDE (platformio.ini, boards, libs, editor, build/check/test, monitor/plotter)
//! 3. Embedded AI Assistant Dock (BYOK + Custom Providers + Datasheet Puller + Full App Control)

use brodus_ai::{
    AiCommand, AiProviderConfig, AiWorkerHandle, ChatMessage, ChatRole, DatasheetEntry,
    DatasheetManager, ProviderPreset, WireProtocol,
};
use brodus_ide::{
    build_project, check_project, detect_toolchains, run_tests, scaffold_project, BoardRegistry,
    BuildResult, DebuggerState, DiagSeverity, Diagnostic, IdeProject, LibraryRegistry, LibrarySpec,
    SerialMonitorState, TestStatus, TestSuiteReport, ToolchainStatus,
};
use brodus_sim::mcu_multi::{McuArch, MultiMcu};
use brodus_sim::registers::{
    generate_register_code, registers_for_arch, RegCategory, RegisterDef,
};
use eframe::egui;
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2};
use std::collections::HashMap;

// ============================================================================
// 1. Animated Register Configuration Panel
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BitDirection {
    Rising,
    Falling,
}

#[derive(Debug, Clone, Default)]
pub struct BitAnimState {
    pub initialized: bool,
    pub prev_bit: bool,
    pub flip_progress: f32,
    pub glow_alpha: f32,
    pub last_direction: Option<BitDirection>,
}

impl BitAnimState {
    pub fn sample(&mut self, bit: bool) {
        if !self.initialized {
            self.initialized = true;
            self.prev_bit = bit;
            return;
        }
        if bit != self.prev_bit {
            self.last_direction = Some(if bit {
                BitDirection::Rising
            } else {
                BitDirection::Falling
            });
            self.flip_progress = 1.0;
            self.glow_alpha = 1.0;
            self.prev_bit = bit;
        }
    }

    pub fn tick(&mut self, dt: f32) -> bool {
        let dt = dt.clamp(0.0, 0.05);
        self.flip_progress *= (-14.0 * dt).exp();
        self.glow_alpha *= (-5.5 * dt).exp();
        if self.flip_progress < 0.005 {
            self.flip_progress = 0.0;
        }
        if self.glow_alpha < 0.005 {
            self.glow_alpha = 0.0;
        }
        self.flip_progress > 0.0 || self.glow_alpha > 0.0
    }
}

pub struct RegPanelState {
    pub category_filter: Option<RegCategory>,
    pub search_query: String,
    pub selected_reg_name: String,
    pub hex_input: String,
    pub hex_error: Option<String>,
    pub bit_anims: HashMap<(u32, u8), BitAnimState>,
    pub last_generated_code: String,
}

impl Default for RegPanelState {
    fn default() -> Self {
        Self {
            category_filter: None,
            search_query: String::new(),
            selected_reg_name: "GPIOA_ODR".into(),
            hex_input: String::new(),
            hex_error: None,
            bit_anims: HashMap::new(),
            last_generated_code: String::new(),
        }
    }
}

pub struct RegPanelOutcome {
    pub injected_code: Option<String>,
    pub register_mutated: bool,
}

impl RegPanelState {
    pub fn draw(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        mcu: &mut MultiMcu,
        dt: f32,
        compact: bool,
    ) -> RegPanelOutcome {
        let arch = mcu.arch();
        let all_regs = registers_for_arch(arch);
        let mut outcome = RegPanelOutcome {
            injected_code: None,
            register_mutated: false,
        };
        let mut animating = false;

        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("Animated Registers — {}", arch.display_name()));
            ui.separator();
            ui.selectable_value(&mut self.category_filter, None, "All");
            ui.selectable_value(&mut self.category_filter, Some(RegCategory::Gpio), "GPIO");
            ui.selectable_value(
                &mut self.category_filter,
                Some(RegCategory::ClockRcc),
                "Clock/RCC",
            );
            ui.selectable_value(&mut self.category_filter, Some(RegCategory::Uart), "UART");
            ui.selectable_value(
                &mut self.category_filter,
                Some(RegCategory::TimerSysTick),
                "Timer/SysTick",
            );
        });

        ui.horizontal(|ui| {
            ui.label("Filter:");
            ui.add(
                egui::TextEdit::singleline(&mut self.search_query)
                    .desired_width(140.0)
                    .hint_text("GPIOA, PORTB..."),
            );
            ui.small("Click any bit tile to toggle live MCU hardware!");
        });

        let filtered: Vec<&RegisterDef> = all_regs
            .iter()
            .filter(|r| {
                self.category_filter
                    .map(|c| r.category == c)
                    .unwrap_or(true)
            })
            .filter(|r| {
                let q = self.search_query.trim().to_ascii_lowercase();
                q.is_empty()
                    || r.name.to_ascii_lowercase().contains(&q)
                    || r.description.to_ascii_lowercase().contains(&q)
            })
            .collect();

        if filtered.is_empty() {
            ui.label("No registers match the current filter.");
            return outcome;
        }

        if !filtered.iter().any(|r| r.name == self.selected_reg_name) {
            self.selected_reg_name = filtered[0].name.to_string();
        }

        // Register selector strip
        egui::ScrollArea::horizontal()
            .id_salt("reg_selector_strip")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for reg in &filtered {
                        let cur = mcu.peek_register(reg.addr);
                        let lbl = if reg.width_bits <= 8 {
                            format!("{} (0x{:02X})", reg.name, cur & 0xFF)
                        } else {
                            format!("{} (0x{:08X})", reg.name, cur)
                        };
                        if ui
                            .selectable_label(self.selected_reg_name == reg.name, lbl)
                            .clicked()
                        {
                            self.selected_reg_name = reg.name.to_string();
                            self.hex_input = format!("0x{:X}", cur);
                            self.hex_error = None;
                        }
                    }
                });
            });

        ui.separator();

        let active_reg = filtered
            .iter()
            .copied()
            .find(|r| r.name == self.selected_reg_name)
            .unwrap_or(filtered[0]);

        let cur_val = mcu.peek_register(active_reg.addr) & active_reg.value_mask();

        // Update animations for all bits of the active register
        for b in 0..active_reg.width_bits {
            let bit_val = ((cur_val >> b) & 1) != 0;
            let anim = self.bit_anims.entry((active_reg.addr, b)).or_default();
            anim.sample(bit_val);
            if anim.tick(dt) {
                animating = true;
            }
        }
        if animating {
            ctx.request_repaint();
        }

        // Register header + Hex/Dec/Reset/CodeGen bar
        ui.horizontal_wrapped(|ui| {
            ui.heading(active_reg.name);
            let addr_lbl = match active_reg.alt_addr_label {
                Some(alt) => format!("@ 0x{:08X} ({alt})", active_reg.addr),
                None => format!("@ 0x{:08X}", active_reg.addr),
            };
            ui.colored_label(Color32::from_rgb(148, 163, 184), addr_lbl);
            if ui.button("Reset").clicked() {
                mcu.write_register(active_reg.addr, active_reg.reset_value);
                outcome.register_mutated = true;
            }
            if ui.button("Insert C Code into IDE").clicked() {
                let code = generate_register_code(arch, active_reg, cur_val);
                self.last_generated_code = code.clone();
                outcome.injected_code = Some(code);
            }
        });
        ui.small(active_reg.description);

        // Live Hex / Dec / Bin display & Hex input
        ui.horizontal_wrapped(|ui| {
            let hex_str = if active_reg.width_bits <= 8 {
                format!("HEX: 0x{:02X}", cur_val & 0xFF)
            } else {
                format!("HEX: 0x{:08X}", cur_val)
            };
            ui.monospace(hex_str);
            ui.separator();
            ui.monospace(format!("DEC: {cur_val}"));
            ui.separator();
            ui.label("Set Hex:");
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.hex_input)
                    .desired_width(92.0)
                    .hint_text("0x01"),
            );
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
                || ui.button("Apply").clicked()
            {
                let trimmed = self
                    .hex_input
                    .trim()
                    .trim_start_matches("0x")
                    .trim_start_matches("0X")
                    .replace('_', "");
                match u32::from_str_radix(&trimmed, 16) {
                    Ok(v) => {
                        mcu.write_register(active_reg.addr, v & active_reg.value_mask());
                        self.hex_error = None;
                        outcome.register_mutated = true;
                    }
                    Err(_) => {
                        self.hex_error = Some("Invalid hex value".into());
                    }
                }
            }
            if let Some(err) = &self.hex_error {
                ui.colored_label(Color32::from_rgb(248, 113, 113), err);
            }
        });

        ui.add_space(6.0);

        // Animated Bit-Grid Renderer (16 bits per row for 32-bit, 8 bits for 8-bit)
        let rows: Vec<(u8, u8)> = if active_reg.width_bits == 32 {
            vec![(31, 16), (15, 0)]
        } else {
            vec![(active_reg.width_bits.saturating_sub(1), 0)]
        };

        let tile_w: f32 = if compact { 26.0 } else { 36.0 };
        let tile_h: f32 = if compact { 32.0 } else { 42.0 };
        let gap: f32 = 4.0;

        for (hi, lo) in rows {
            let count = (hi - lo + 1) as usize;
            let total_w = count as f32 * (tile_w + gap);
            let (rect, _) = ui.allocate_exact_size(Vec2::new(total_w, tile_h + 24.0), Sense::hover());
            let painter = ui.painter_at(rect);

            for idx in 0..count {
                let bit = hi - idx as u8;
                let x = rect.min.x + idx as f32 * (tile_w + gap);
                let base_tile = Rect::from_min_size(Pos2::new(x, rect.min.y + 14.0), Vec2::new(tile_w, tile_h));

                let bit_val = ((cur_val >> bit) & 1) != 0;
                let field = active_reg.field_for_bit(bit);
                let writable = field.map(|f| f.access.is_writable()).unwrap_or(true);
                let accent = field
                    .map(|f| Color32::from_rgb(f.color_rgb[0], f.color_rgb[1], f.color_rgb[2]))
                    .unwrap_or(Color32::from_rgb(71, 85, 105));

                let anim = self
                    .bit_anims
                    .get(&(active_reg.addr, bit))
                    .cloned()
                    .unwrap_or_default();

                // Bit index label above tile
                painter.text(
                    Pos2::new(base_tile.center().x, rect.min.y + 6.0),
                    Align2::CENTER_CENTER,
                    format!("{bit}"),
                    FontId::monospace(9.5),
                    Color32::from_rgb(148, 163, 184),
                );

                // Smooth vertical flip-card animation on bit transition
                let flip_squeeze =
                    (1.0 - 0.80 * (anim.flip_progress * std::f32::consts::PI).sin().abs())
                        .max(0.18);
                let anim_h = tile_h * flip_squeeze;
                let anim_tile = Rect::from_center_size(base_tile.center(), Vec2::new(tile_w, anim_h));

                // Outer bloom halo when bit transitions
                if anim.glow_alpha > 0.01 {
                    let glow_rgb = match anim.last_direction {
                        Some(BitDirection::Rising) => (34, 197, 94),
                        Some(BitDirection::Falling) => (245, 158, 11),
                        None => (56, 189, 248),
                    };
                    let a = (anim.glow_alpha * 135.0).clamp(0.0, 255.0) as u8;
                    painter.rect_filled(
                        base_tile.expand(3.5),
                        6.0,
                        Color32::from_rgba_unmultiplied(glow_rgb.0, glow_rgb.1, glow_rgb.2, a),
                    );
                }

                let fill = if bit_val {
                    Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 215)
                } else {
                    Color32::from_rgb(24, 30, 42)
                };
                let border = if writable {
                    Stroke::new(1.4_f32, accent)
                } else {
                    Stroke::new(1.0_f32, Color32::from_rgb(75, 85, 99))
                };

                painter.rect_filled(anim_tile, 4.0, fill);
                painter.rect_stroke(anim_tile, 4.0, border);
                painter.text(
                    anim_tile.center(),
                    Align2::CENTER_CENTER,
                    if bit_val { "1" } else { "0" },
                    FontId::monospace(if compact { 13.0 } else { 15.0 }),
                    if bit_val {
                        Color32::WHITE
                    } else {
                        Color32::from_rgb(148, 163, 184)
                    },
                );

                // Field color bar under tile
                painter.line_segment(
                    [
                        Pos2::new(base_tile.min.x + 2.0, base_tile.max.y + 4.0),
                        Pos2::new(base_tile.max.x - 2.0, base_tile.max.y + 4.0),
                    ],
                    Stroke::new(2.5_f32, accent),
                );

                let id = ui.make_persistent_id(("reg_bit", active_reg.addr, bit));
                let resp = ui.interact(base_tile, id, Sense::click());
                if resp.clicked() && writable {
                    let toggled = cur_val ^ (1u32 << bit);
                    mcu.write_register(active_reg.addr, toggled);
                    outcome.register_mutated = true;
                }
                resp.on_hover_ui(|ui| {
                    if let Some(f) = field {
                        ui.strong(format!("{} [{}:{}] ({})", f.name, f.bit_high, f.bit_low, f.access.short_label()));
                        ui.label(f.description);
                        if let Some(dec) = f.decode_label(cur_val) {
                            ui.colored_label(Color32::LIGHT_GREEN, format!("Active: {dec}"));
                        }
                    } else {
                        ui.strong(format!("Bit {bit}"));
                        ui.label("Reserved / unmapped bit");
                    }
                    let reset_bit = (active_reg.reset_value >> bit) & 1;
                    ui.small(format!("Reset value: {reset_bit}"));
                });
            }
        }

        // Decoded Bit-Fields & Enum Dropdowns
        ui.add_space(4.0);
        egui::ScrollArea::vertical()
            .id_salt("reg_fields_list")
            .max_height(if compact { 160.0 } else { 260.0 })
            .show(ui, |ui| {
                for f in active_reg.fields {
                    let fval = f.extract(cur_val);
                    let accent = Color32::from_rgb(f.color_rgb[0], f.color_rgb[1], f.color_rgb[2]);
                    ui.horizontal(|ui| {
                        ui.colored_label(accent, format!("■ {} [{}:{}]", f.name, f.bit_high, f.bit_low));
                        ui.small(format!("({})", f.access.short_label()));
                        if !f.enums.is_empty() && f.access.is_writable() {
                            let cur_label = f.decode_label(cur_val).unwrap_or("Custom");
                            egui::ComboBox::from_id_salt(("field_cb", active_reg.addr, f.name))
                                .selected_text(cur_label)
                                .show_ui(ui, |ui| {
                                    for opt in f.enums {
                                        if ui
                                            .selectable_label(fval == opt.value, opt.label)
                                            .clicked()
                                        {
                                            let next = f.insert(cur_val, opt.value);
                                            mcu.write_register(active_reg.addr, next);
                                            outcome.register_mutated = true;
                                        }
                                    }
                                });
                        } else {
                            ui.monospace(format!("= 0x{fval:X}"));
                        }
                        ui.small(f.description);
                    });
                }
            });

        if !self.last_generated_code.is_empty() {
            ui.separator();
            ui.small("Generated C snippet:");
            ui.code(&self.last_generated_code);
        }

        outcome
    }
}

// ============================================================================
// 2. PlatformIO-Style Embedded Systems IDE Panel
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdeBottomTab {
    Problems,
    SerialMonitor,
    TestResults,
    Toolchains,
}

pub struct IdePanelState {
    pub project: IdeProject,
    pub active_file: String,
    pub board_search: String,
    pub lib_search: String,
    pub show_reg_drawer: bool,
    pub bottom_tab: IdeBottomTab,
    pub last_build: Option<BuildResult>,
    pub check_findings: Vec<Diagnostic>,
    pub last_tests: Option<TestSuiteReport>,
    pub monitor: SerialMonitorState,
    pub debugger: DebuggerState,
    pub toolchains: ToolchainStatus,
    pub status_banner: String,
}

impl Default for IdePanelState {
    fn default() -> Self {
        let project = scaffold_project("BrodusFirmware", "disco_f407vg", Some("stm32cube"), Some(115200))
            .unwrap_or_else(|_| IdeProject {
                name: "BrodusFirmware".into(),
                active_env: "uno".into(),
                config: Default::default(),
                files: Default::default(),
            });
        let active_file = if project.files.contains_key("src/main.c") {
            "src/main.c".into()
        } else {
            "platformio.ini".into()
        };
        let last_build = Some(build_project(&project, None));
        Self {
            project,
            active_file,
            board_search: String::new(),
            lib_search: String::new(),
            show_reg_drawer: true,
            bottom_tab: IdeBottomTab::SerialMonitor,
            last_build,
            check_findings: Vec::new(),
            last_tests: None,
            monitor: SerialMonitorState::default(),
            debugger: DebuggerState::default(),
            toolchains: detect_toolchains(),
            status_banner: "PlatformIO IDE ready — Build, Check, Test, or Flash directly to Live 3D Sim.".into(),
        }
    }
}

pub struct IdePanelOutcome {
    pub flash_to_sim: Option<(McuArch, String)>,
}

impl IdePanelState {
    pub fn insert_code_snippet(&mut self, snippet: &str) {
        let target = if self.active_file.starts_with("src/") {
            self.active_file.clone()
        } else if self.project.files.contains_key("src/main.c") {
            "src/main.c".to_string()
        } else if self.project.files.contains_key("src/main.cpp") {
            "src/main.cpp".to_string()
        } else {
            self.active_file.clone()
        };
        if let Some(buf) = self.project.files.get_mut(&target) {
            buf.push('\n');
            buf.push_str(snippet);
            self.active_file = target;
            self.status_banner = "Inserted register C initialization code into active source file.".into();
        }
    }

    pub fn draw(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        reg_panel: &mut RegPanelState,
        mcu: &mut MultiMcu,
        dt: f32,
    ) -> IdePanelOutcome {
        let mut outcome = IdePanelOutcome { flash_to_sim: None };

        // Top PlatformIO Action Bar
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("PlatformIO IDE — {} [env:{}]", self.project.name, self.project.active_env));
            ui.separator();
            if ui.button("🔨 Build").clicked() {
                let res = build_project(&self.project, None);
                self.status_banner = if res.ok {
                    format!(
                        "Build SUCCEEDED ({}): Flash {:.1}% ({} B), RAM {:.1}% ({} B)",
                        res.board_id,
                        res.memory.flash_pct,
                        res.memory.flash_used,
                        res.memory.ram_pct,
                        res.memory.ram_used
                    )
                } else {
                    format!("Build FAILED with {} diagnostic(s)", res.diagnostics.len())
                };
                self.last_build = Some(res);
                self.bottom_tab = IdeBottomTab::Problems;
            }
            if ui.button("⚡ Upload to Live 3D Sim").clicked() {
                let res = build_project(&self.project, None);
                if res.ok {
                    let arch = McuArch::from_name(&res.target_sim_arch).unwrap_or(McuArch::ArmCortexM);
                    let prog = if arch.is_source_based() {
                        res.sim_program_source.clone()
                    } else {
                        arch.default_program().to_string()
                    };
                    self.status_banner = format!("Flashed {} onto Live 3D PCB Simulator!", arch.display_name());
                    outcome.flash_to_sim = Some((arch, prog));
                } else {
                    self.status_banner = "Cannot upload: fix build errors first.".into();
                }
                self.last_build = Some(res);
            }
            if ui.button("🔍 Check (pio check)").clicked() {
                self.check_findings = check_project(&self.project);
                self.status_banner = format!("Static analysis complete: {} finding(s)", self.check_findings.len());
                self.bottom_tab = IdeBottomTab::Problems;
            }
            if ui.button("🧪 Test (pio test)").clicked() {
                let rep = run_tests(&self.project);
                self.status_banner = format!("Unity tests: {}/{} passed", rep.passed, rep.total);
                self.last_tests = Some(rep);
                self.bottom_tab = IdeBottomTab::TestResults;
            }
            if ui.button("🐞 Step Debug").clicked() {
                mcu.step();
                self.status_banner = format!("Stepped MCU -> tick {} | GPIO OUT 0x{:02X}", mcu.ticks(), mcu.gpio_out());
            }
            ui.checkbox(&mut self.show_reg_drawer, "Live Register Config Panel");
        });

        // Flash & RAM Memory Usage Bars
        if let Some(bld) = &self.last_build {
            ui.horizontal(|ui| {
                let flash_frac = (bld.memory.flash_pct / 100.0).clamp(0.0, 1.0) as f32;
                let ram_frac = (bld.memory.ram_pct / 100.0).clamp(0.0, 1.0) as f32;
                ui.label("Flash:");
                ui.add(
                    egui::ProgressBar::new(flash_frac)
                        .desired_width(140.0)
                        .text(format!("{:.1}% ({} / {} B)", bld.memory.flash_pct, bld.memory.flash_used, bld.memory.flash_total)),
                );
                ui.label("RAM:");
                ui.add(
                    egui::ProgressBar::new(ram_frac)
                        .desired_width(140.0)
                        .text(format!("{:.1}% ({} / {} B)", bld.memory.ram_pct, bld.memory.ram_used, bld.memory.ram_total)),
                );
                ui.small(&self.status_banner);
            });
        }
        ui.separator();

        // Main Split: Left Sidebar (Files, Boards, Libs) | Center Editor | Optional Right Register Configurator
        ui.columns(if self.show_reg_drawer { 3 } else { 2 }, |cols| {
            // Column 0: Explorer + Board Switcher + Library Manager
            cols[0].strong("Project Explorer");
            let file_keys: Vec<String> = self.project.files.keys().cloned().collect();
            for path in file_keys {
                if cols[0]
                    .selectable_label(self.active_file == path, &path)
                    .clicked()
                {
                    self.active_file = path;
                }
            }

            cols[0].separator();
            cols[0].strong("Boards Registry (10)");
            cols[0].add(
                egui::TextEdit::singleline(&mut self.board_search)
                    .desired_width(150.0)
                    .hint_text("Search stm32, esp32, uno..."),
            );
            egui::ScrollArea::vertical()
                .id_salt("ide_boards_scroll")
                .max_height(130.0)
                .show(&mut cols[0], |ui| {
                    for b in BoardRegistry::search(&self.board_search) {
                        let selected = self.project.active_env == b.id;
                        if ui
                            .selectable_label(selected, format!("{} ({} MHz)", b.name, b.f_cpu_hz / 1_000_000))
                            .clicked()
                        {
                            if let Ok(new_proj) = scaffold_project(&self.project.name, b.id, None, Some(115200)) {
                                self.active_file = if new_proj.files.contains_key("src/main.cpp") {
                                    "src/main.cpp".into()
                                } else {
                                    "src/main.c".into()
                                };
                                self.project = new_proj;
                                self.last_build = Some(build_project(&self.project, None));
                                self.status_banner = format!("Switched PlatformIO target to {} ({})", b.name, b.mcu);
                            }
                        }
                    }
                });

            cols[0].separator();
            cols[0].strong("Library Manager (lib_deps)");
            cols[0].add(
                egui::TextEdit::singleline(&mut self.lib_search)
                    .desired_width(150.0)
                    .hint_text("Search ArduinoJson, FreeRTOS..."),
            );
            egui::ScrollArea::vertical()
                .id_salt("ide_libs_scroll")
                .max_height(130.0)
                .show(&mut cols[0], |ui| {
                    for lib in LibraryRegistry::search(&self.lib_search, None) {
                        ui.horizontal(|ui| {
                            if ui.small_button("+").clicked() {
                                if let Ok(spec) = LibrarySpec::parse(&format!("{}@^{}", lib.id, lib.latest_version)) {
                                    let env = self.project.active_env.clone();
                                    let _ = LibraryRegistry::add_to_config(&mut self.project.config, &env, &spec);
                                    self.project.sync_ini_from_config();
                                    self.status_banner = format!("Added {} to platformio.ini lib_deps", lib.name);
                                }
                            }
                            ui.small(format!("{} ({})", lib.name, lib.latest_version));
                        });
                    }
                });

            // Column 1: Source Code Editor + Bottom Diagnostics/Monitor/Tests
            cols[1].horizontal(|ui| {
                ui.strong(format!("Editor: {}", self.active_file));
                if ui.small_button("Toggle BP Line 1").clicked() {
                    self.debugger.toggle_breakpoint(&self.active_file, 1);
                }
                if !self.debugger.breakpoints.is_empty() {
                    ui.colored_label(
                        Color32::from_rgb(248, 113, 113),
                        format!("BPs: {}", self.debugger.breakpoints.len()),
                    );
                }
            });
            egui::ScrollArea::vertical()
                .id_salt("ide_code_editor_scroll")
                .max_height(260.0)
                .show(&mut cols[1], |ui| {
                    if let Some(buf) = self.project.files.get_mut(&self.active_file) {
                        ui.add(
                            egui::TextEdit::multiline(buf)
                                .code_editor()
                                .desired_rows(16)
                                .desired_width(f32::INFINITY),
                        );
                    }
                });

            cols[1].separator();
            cols[1].horizontal(|ui| {
                ui.selectable_value(&mut self.bottom_tab, IdeBottomTab::SerialMonitor, "Serial Monitor");
                ui.selectable_value(&mut self.bottom_tab, IdeBottomTab::Problems, "Problems");
                ui.selectable_value(&mut self.bottom_tab, IdeBottomTab::TestResults, "Unit Tests");
                ui.selectable_value(&mut self.bottom_tab, IdeBottomTab::Toolchains, "Toolchains");
            });

            egui::ScrollArea::vertical()
                .id_salt("ide_bottom_scroll")
                .max_height(130.0)
                .show(&mut cols[1], |ui| match self.bottom_tab {
                    IdeBottomTab::SerialMonitor => {
                        let uart = mcu.uart_string();
                        ui.monospace(format!("Baud: {} | Live MCU UART:\n{}", self.monitor.baud, if uart.is_empty() { "(waiting for TX...)" } else { &uart }));
                    }
                    IdeBottomTab::Problems => {
                        let mut count = 0;
                        if let Some(b) = &self.last_build {
                            for d in &b.diagnostics {
                                count += 1;
                                let col = match d.severity {
                                    DiagSeverity::Error => Color32::from_rgb(248, 113, 113),
                                    DiagSeverity::Warning => Color32::from_rgb(251, 191, 36),
                                    DiagSeverity::Info => Color32::LIGHT_BLUE,
                                };
                                ui.colored_label(col, format!("[{}] {}:{} — {}", d.code, d.file, d.line, d.message));
                            }
                        }
                        for d in &self.check_findings {
                            count += 1;
                            ui.colored_label(Color32::from_rgb(251, 191, 36), format!("[{}] {}:{} — {}", d.code, d.file, d.line, d.message));
                        }
                        if count == 0 {
                            ui.colored_label(Color32::LIGHT_GREEN, "No problems detected.");
                        }
                    }
                    IdeBottomTab::TestResults => {
                        if let Some(rep) = &self.last_tests {
                            ui.strong(format!("Unity Suite [{}]: {}/{} Passed", rep.env, rep.passed, rep.total));
                            for c in &rep.cases {
                                let col = if c.status == TestStatus::Passed {
                                    Color32::LIGHT_GREEN
                                } else {
                                    Color32::from_rgb(248, 113, 113)
                                };
                                ui.colored_label(col, format!("{:?} — {} ({}:{})", c.status, c.name, c.file, c.line));
                            }
                        } else {
                            ui.label("Click 'Test (pio test)' to run Unity embedded unit tests.");
                        }
                    }
                    IdeBottomTab::Toolchains => {
                        ui.small(format!("PlatformIO CLI (pio): {}", self.toolchains.pio.as_deref().unwrap_or("Not installed (using built-in Brodus simulator)")));
                        ui.small(format!("arm-none-eabi-gcc: {}", self.toolchains.arm_none_eabi_gcc.as_deref().unwrap_or("Not installed")));
                        ui.small(format!("avr-gcc: {}", self.toolchains.avr_gcc.as_deref().unwrap_or("Not installed")));
                        ui.small(format!("riscv32-esp-elf-gcc: {}", self.toolchains.riscv32_esp_elf_gcc.as_deref().unwrap_or("Not installed")));
                    }
                });

            // Column 2 (optional): Live Animated Register Config Panel while editing code!
            if self.show_reg_drawer {
                let reg_out = reg_panel.draw(&mut cols[2], ctx, mcu, dt, true);
                if let Some(code) = reg_out.injected_code {
                    self.insert_code_snippet(&code);
                }
            }
        });

        outcome
    }
}

// ============================================================================
// 3. Embedded AI Assistant Dock (BYOK + Custom Providers + Datasheets)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiSubTab {
    Chat,
    Datasheets,
    ProviderConfig,
}

pub struct AiPanelState {
    pub open: bool,
    pub sub_tab: AiSubTab,
    pub config: AiProviderConfig,
    pub show_api_key: bool,
    pub config_status: String,
    pub prompt_input: String,
    pub busy: bool,
    pub status_line: String,
    pub messages: Vec<ChatMessage>,
    pub worker: AiWorkerHandle,
    pub datasheets: DatasheetManager,
    pub ds_query: String,
    pub ds_custom_url: String,
    pub ds_selected: Option<DatasheetEntry>,
    pub ds_status: String,
}

impl Default for AiPanelState {
    fn default() -> Self {
        let config = AiProviderConfig::load_local();
        let worker = AiWorkerHandle::spawn(config.clone());
        let datasheets = DatasheetManager::new();
        let ds_selected = datasheets.all_builtin().first().cloned();
        Self {
            open: false,
            sub_tab: AiSubTab::Chat,
            config,
            show_api_key: false,
            config_status: String::new(),
            prompt_input: String::new(),
            busy: false,
            status_line: "Ready — Configure your BYOK/Custom provider or ask Brodus AI to control any feature.".into(),
            messages: vec![ChatMessage {
                role: ChatRole::Assistant,
                text: "Hi! I'm Brodus AI. I can pull component & MCU datasheets, toggle live register bits, run SPICE & 3D multi-MCU simulations, autoroute PCBs, and build/check/test PlatformIO projects. Set your API key or Ollama/Custom URL in the Provider tab to begin.".into(),
            }],
            worker,
            datasheets,
            ds_query: String::new(),
            ds_custom_url: String::new(),
            ds_selected,
            ds_status: "16 built-in MCU/component datasheets + live HTTP puller ready.".into(),
        }
    }
}

impl AiPanelState {
    pub fn send_prompt(&mut self, text: String, context_snapshot: String) {
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() || self.busy {
            return;
        }
        self.messages.push(ChatMessage {
            role: ChatRole::User,
            text: trimmed.clone(),
        });
        self.busy = true;
        self.status_line = "Sending request...".into();
        let _ = self.worker.tx.send(AiCommand::SendPrompt {
            user_text: trimmed,
            context_snapshot,
        });
    }

    pub fn draw_ui(&mut self, ui: &mut egui::Ui, context_snapshot: String) {
        ui.horizontal(|ui| {
            ui.strong("🤖 Brodus AI Copilot");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("✕").clicked() {
                    self.open = false;
                }
            });
        });
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.sub_tab, AiSubTab::Chat, "Chat");
            ui.selectable_value(&mut self.sub_tab, AiSubTab::Datasheets, "Datasheets");
            ui.selectable_value(&mut self.sub_tab, AiSubTab::ProviderConfig, "BYOK / Provider");
        });
        ui.separator();

        match self.sub_tab {
            AiSubTab::Chat => {
                ui.small(format!(
                    "Active: {} · {} ({})",
                    self.config.preset.label(),
                    self.config.model,
                    if self.busy { "Working..." } else { "Idle" }
                ));
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button("Pull STM32F407 Datasheet").clicked() {
                        self.send_prompt(
                            "Pull the STM32F407VG datasheet and summarize its GPIOA/USART1 register base addresses and voltage limits.".into(),
                            context_snapshot.clone(),
                        );
                    }
                    if ui.small_button("Turn On 3D LED via Reg").clicked() {
                        self.send_prompt(
                            "Switch live 3D simulation to ARM Cortex-M, set GPIOA_MODER bit 0 to Output and GPIOA_ODR bit 0 to 1, and inject the C code into the IDE.".into(),
                            context_snapshot.clone(),
                        );
                    }
                    if ui.small_button("Build & Check IDE").clicked() {
                        self.send_prompt(
                            "Run ide_build, ide_check, and ide_test on the active PlatformIO project and report Flash/RAM usage.".into(),
                            context_snapshot.clone(),
                        );
                    }
                });
                ui.separator();

                egui::ScrollArea::vertical()
                    .id_salt("ai_chat_scroll")
                    .max_height(360.0)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for m in &self.messages {
                            let (prefix, col) = match m.role {
                                ChatRole::User => ("You", Color32::from_rgb(96, 165, 250)),
                                ChatRole::Assistant => ("Brodus AI", Color32::from_rgb(74, 222, 128)),
                                ChatRole::ToolLog => ("Tool", Color32::from_rgb(251, 191, 36)),
                                ChatRole::SystemError => ("Error", Color32::from_rgb(248, 113, 113)),
                            };
                            ui.colored_label(col, prefix);
                            ui.label(&m.text);
                            ui.add_space(4.0);
                        }
                    });

                ui.separator();
                ui.small(&self.status_line);
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.prompt_input)
                            .desired_width(200.0)
                            .hint_text("Ask Brodus AI to control anything..."),
                    );
                    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (ui.button("Send").clicked() || enter) && !self.busy {
                        let txt = std::mem::take(&mut self.prompt_input);
                        self.send_prompt(txt, context_snapshot);
                    }
                    if ui.small_button("Clear").clicked() {
                        self.messages.clear();
                        let _ = self.worker.tx.send(AiCommand::ClearHistory);
                    }
                });
            }
            AiSubTab::Datasheets => {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.ds_query)
                            .desired_width(145.0)
                            .hint_text("STM32F407, ESP32-C3, NE555..."),
                    );
                    if ui.button("Pull Live").clicked() {
                        let q = self.ds_query.trim().to_string();
                        let u = self.ds_custom_url.trim().to_string();
                        let url_opt = if u.is_empty() { None } else { Some(u.as_str()) };
                        match self.datasheets.lookup(&q, true, url_opt) {
                            Ok(entry) => {
                                self.ds_status = format!("Pulled datasheet for {}", entry.part_number);
                                self.ds_selected = Some(entry);
                            }
                            Err(e) => self.ds_status = e,
                        }
                    }
                });
                ui.add(
                    egui::TextEdit::singleline(&mut self.ds_custom_url)
                        .desired_width(f32::INFINITY)
                        .hint_text("Optional direct datasheet PDF/HTML URL..."),
                );
                ui.small(&self.ds_status);
                ui.separator();

                let matches = self.datasheets.search_builtin(&self.ds_query);
                egui::ScrollArea::horizontal()
                    .id_salt("ds_chips")
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for d in matches {
                                let sel = self
                                    .ds_selected
                                    .as_ref()
                                    .map(|s| s.part_number == d.part_number)
                                    .unwrap_or(false);
                                if ui.selectable_label(sel, &d.part_number).clicked() {
                                    self.ds_selected = Some(d);
                                }
                            }
                        });
                    });

                ui.separator();
                if let Some(ds) = &self.ds_selected {
                    egui::ScrollArea::vertical()
                        .id_salt("ds_detail_scroll")
                        .show(ui, |ui| {
                            ui.heading(&ds.part_number);
                            ui.small(format!("{} · {}", ds.manufacturer, ds.category));
                            ui.label(format!("Supply: {}", ds.supply_voltage));
                            ui.label(format!("Max Current: {}", ds.max_current));
                            if !ds.package_pinout.is_empty() {
                                ui.strong("Pinout:");
                                for p in &ds.package_pinout {
                                    ui.small(p);
                                }
                            }
                            if !ds.key_specs.is_empty() {
                                ui.strong("Key Specs:");
                                for (k, v) in &ds.key_specs {
                                    ui.small(format!("• {k}: {v}"));
                                }
                            }
                            if !ds.register_bases.is_empty() {
                                ui.strong("Register Bases:");
                                for (k, v) in &ds.register_bases {
                                    ui.monospace(format!("{k} = {v}"));
                                }
                            }
                            ui.hyperlink_to("Official Datasheet PDF / Page", &ds.official_url);
                            if let Some(ex) = &ds.live_excerpt {
                                ui.separator();
                                ui.strong("Live Fetched Excerpt:");
                                ui.small(ex);
                            }
                        });
                }
            }
            AiSubTab::ProviderConfig => {
                ui.strong("BYOK & Custom AI Provider Settings");
                ui.horizontal(|ui| {
                    ui.label("Preset:");
                    egui::ComboBox::from_id_salt("ai_preset_cb")
                        .selected_text(self.config.preset.label())
                        .show_ui(ui, |ui| {
                            for &p in ProviderPreset::all() {
                                if ui.selectable_label(self.config.preset == p, p.label()).clicked() {
                                    let old_key = self.config.api_key.clone();
                                    self.config = AiProviderConfig::from_preset(p);
                                    if p == ProviderPreset::Custom {
                                        self.config.api_key = old_key;
                                    }
                                }
                            }
                        });
                });
                ui.horizontal(|ui| {
                    ui.label("Protocol:");
                    egui::ComboBox::from_id_salt("ai_proto_cb")
                        .selected_text(self.config.protocol.label())
                        .show_ui(ui, |ui| {
                            for proto in [
                                WireProtocol::OpenAiCompat,
                                WireProtocol::AnthropicMessages,
                                WireProtocol::GoogleGemini,
                            ] {
                                ui.selectable_value(&mut self.config.protocol, proto, proto.label());
                            }
                        });
                });
                ui.label("Base URL:");
                ui.add(egui::TextEdit::singleline(&mut self.config.base_url).desired_width(f32::INFINITY));
                ui.label("Model:");
                ui.add(egui::TextEdit::singleline(&mut self.config.model).desired_width(f32::INFINITY));
                ui.horizontal(|ui| {
                    ui.label("API Key:");
                    ui.checkbox(&mut self.show_api_key, "Reveal");
                });
                ui.add(
                    egui::TextEdit::singleline(&mut self.config.api_key)
                        .password(!self.show_api_key)
                        .desired_width(f32::INFINITY)
                        .hint_text("sk-... / AIza... / sk-ant-..."),
                );
                ui.small(format!("Masked: {}", self.config.masked_api_key()));
                ui.horizontal(|ui| {
                    if ui.button("Save Local & Apply").clicked() {
                        let _ = self.worker.tx.send(AiCommand::UpdateConfig(self.config.clone()));
                        match self.config.save_local() {
                            Ok(path) => {
                                self.config_status = format!("Saved to {}", path.display());
                            }
                            Err(e) => self.config_status = format!("Applied in memory (save failed: {e})"),
                        }
                    }
                });
                if !self.config_status.is_empty() {
                    ui.small(&self.config_status);
                }
            }
        }
    }
}
