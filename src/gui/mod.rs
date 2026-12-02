//! Native `eframe`/`egui` desktop dashboard with custom matte dark theme and tray integration.

pub mod dashboard;
pub mod icons;
pub mod mappings;
pub mod settings;
pub mod theme;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{Receiver, Sender};
use egui::{
    Align, CentralPanel, Color32, CornerRadius, Frame, Layout, Margin, Panel, RichText, Stroke,
    ViewportBuilder, ViewportCommand,
};

use crate::config::{
    AppConfig, ConfigError, icons_dir_for_config, load_config, save_config_atomic,
};
use crate::engine::{ConnectionStatus, EngineCommand, EngineHandle, EngineSnapshot, ManualStatus};
use crate::gui::dashboard::{
    CustomStatusModalResult, CustomStatusModalState, DashboardAction, show_custom_status_modal,
};
use crate::gui::icons::IconStore;
use crate::gui::mappings::MappingsState;
use crate::gui::settings::SettingsForm;
use crate::mappings::MappingCatalog;
use crate::tray::{SystemTrayController, UiCommand};

const VISIBLE_REPAINT_INTERVAL: Duration = Duration::from_millis(500);
const HIDDEN_POLL_INTERVAL: Duration = Duration::from_millis(250);
const DEBOUNCE_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Shared slot holding the active `egui::Context` so background threads (engine updates,
/// single-instance wake listener) can trigger immediate repaints.
pub type RepaintSlot = Arc<Mutex<Option<egui::Context>>>;

/// Startup configuration passed from `main.rs` into [`run_gui`].
pub struct GuiLaunchOptions {
    pub start_minimized: bool,
    pub initial_config: AppConfig,
    pub config_path: PathBuf,
    pub custom_config_override: Option<PathBuf>,
    pub startup_config_error: Option<String>,
    pub engine: EngineHandle,
    pub ui_tx: Sender<UiCommand>,
    pub ui_rx: Receiver<UiCommand>,
    pub repaint_slot: RepaintSlot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Activity,
    Mappings,
    Settings,
}

/// Verifies that an existing `config.json` on disk is valid JSON before allowing writes or
/// side-effecting Registry updates.
pub fn verify_config_not_corrupt(config_path: &Path) -> Result<(), String> {
    if config_path.exists() {
        match load_config(config_path) {
            Ok(_) => {}
            Err(ConfigError::Parse { source, .. }) => {
                return Err(format!(
                    "Cannot save: existing config.json contains invalid JSON ({source}). Repair or back up the file first."
                ));
            }
            Err(err) => {
                return Err(format!("Cannot save config.json: {err}"));
            }
        }
    }
    Ok(())
}

/// Validates existing on-disk JSON before atomically writing `cfg`.
///
/// Refuses to overwrite a corrupt `config.json` with `{}` or partial state.
pub fn save_config_safely(cfg: &AppConfig, config_path: &Path) -> Result<(), String> {
    verify_config_not_corrupt(config_path)?;
    save_config_atomic(cfg, config_path).map_err(|err| format!("Failed to save config.json: {err}"))
}

/// Launches the native `eframe`/`egui` desktop dashboard.
pub fn run_gui(opts: GuiLaunchOptions) -> Result<(), String> {
    let GuiLaunchOptions {
        start_minimized,
        initial_config,
        config_path,
        custom_config_override,
        startup_config_error,
        engine,
        ui_tx,
        ui_rx,
        repaint_slot,
    } = opts;

    let viewport = ViewportBuilder::default()
        .with_title("ZenRPC")
        .with_inner_size([780.0, 600.0])
        .with_min_inner_size([700.0, 480.0])
        .with_visible(!start_minimized)
        .with_icon(Arc::new(theme::app_window_icon()));

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "ZenRPC",
        options,
        Box::new(move |cc| {
            theme::install_fonts(&cc.egui_ctx);
            theme::apply_theme(&cc.egui_ctx);

            if let Ok(mut guard) = repaint_slot.lock() {
                *guard = Some(cc.egui_ctx.clone());
            }

            let tray =
                match SystemTrayController::new(true, engine.clone(), ui_tx, config_path.clone()) {
                    Ok(controller) => Some(controller),
                    Err(err) => {
                        tracing::warn!(
                            error = %err,
                            "system tray unavailable; running GUI without tray icon"
                        );
                        None
                    }
                };

            let visible = if start_minimized && tray.is_none() {
                cc.egui_ctx
                    .send_viewport_cmd(ViewportCommand::Visible(true));
                true
            } else {
                !start_minimized
            };

            Ok(Box::new(ZenRpcApp::new(
                visible,
                initial_config,
                config_path,
                custom_config_override,
                startup_config_error,
                engine,
                tray,
                ui_rx,
                repaint_slot,
            )))
        }),
    )
    .map_err(|err| format!("GUI runtime error: {err}"))
}

struct ZenRpcApp {
    active_tab: ActiveTab,
    config: AppConfig,
    config_path: PathBuf,
    custom_config_override: Option<PathBuf>,
    catalog: MappingCatalog,
    catalog_revision: u64,
    engine: EngineHandle,
    tray: Option<SystemTrayController>,
    ui_rx: Receiver<UiCommand>,
    repaint_slot: RepaintSlot,
    icons: IconStore,
    mappings_state: MappingsState,
    settings_form: SettingsForm,
    custom_status_modal: Option<CustomStatusModalState>,
    last_manual_status: Option<ManualStatus>,
    dashboard_note: Option<(String, bool)>,
    startup_config_warning: Option<String>,
    visible: bool,
    hide_enforce_ticks: u8,
    quitting: bool,
    shutdown_sent: bool,
    last_config_version: u64,
    last_reload_seq: u64,
    pending_self_config_updates: u64,
    pending_manual_reload: bool,
}

impl ZenRpcApp {
    #[allow(clippy::too_many_arguments)]
    fn new(
        visible: bool,
        initial_config: AppConfig,
        config_path: PathBuf,
        custom_config_override: Option<PathBuf>,
        startup_config_error: Option<String>,
        engine: EngineHandle,
        tray: Option<SystemTrayController>,
        ui_rx: Receiver<UiCommand>,
        repaint_slot: RepaintSlot,
    ) -> Self {
        let icons_dir = icons_dir_for_config(&config_path);
        let catalog = MappingCatalog::with_title_rules_and_builtins(
            &initial_config.custom_mappings,
            &initial_config.title_rules,
            initial_config.use_builtin_title_rules,
        );
        let autostart_enabled = crate::platform::is_autostart_enabled();
        let settings_form =
            SettingsForm::from_config_with_autostart(&initial_config, autostart_enabled);
        let snap = engine.snapshot();
        let last_config_version = snap.config_version;
        let last_reload_seq = snap.reload_seq;

        Self {
            active_tab: ActiveTab::Activity,
            config: initial_config,
            config_path,
            custom_config_override,
            catalog,
            catalog_revision: 0,
            engine,
            tray,
            ui_rx,
            repaint_slot,
            icons: IconStore::new(icons_dir),
            mappings_state: MappingsState::default(),
            settings_form,
            custom_status_modal: None,
            last_manual_status: None,
            dashboard_note: None,
            startup_config_warning: startup_config_error,
            visible,
            hide_enforce_ticks: if !visible { 12 } else { 0 },
            quitting: false,
            shutdown_sent: false,
            last_config_version,
            last_reload_seq,
            pending_self_config_updates: 0,
            pending_manual_reload: false,
        }
    }

    fn send_shutdown_once(&mut self) {
        if !self.shutdown_sent {
            self.shutdown_sent = true;
            let _ = self.engine.send(EngineCommand::Shutdown);
        }
    }

    /// Applies an update initiated by the Settings tab without resetting `settings_form`
    /// (preserving save confirmation / error feedback) or invalidating icon textures.
    fn apply_settings_config(&mut self, next_cfg: AppConfig) {
        self.config = next_cfg.clone();
        self.pending_self_config_updates = self.pending_self_config_updates.saturating_add(1);
        let _ = self.engine.send(EngineCommand::ApplyConfig(next_cfg));
    }

    /// Applies an update initiated by the Mappings tab without wiping unsaved Settings edits
    /// or forcing a full icon texture wipe.
    fn apply_mappings_config(&mut self, next_cfg: AppConfig) {
        self.catalog = MappingCatalog::with_title_rules_and_builtins(
            &next_cfg.custom_mappings,
            &next_cfg.title_rules,
            next_cfg.use_builtin_title_rules,
        );
        self.catalog_revision = self.catalog_revision.saturating_add(1);
        self.config = next_cfg.clone();
        self.pending_self_config_updates = self.pending_self_config_updates.saturating_add(1);
        let _ = self.engine.send(EngineCommand::ApplyConfig(next_cfg));
    }

    fn render_top_bar(&mut self, ui: &mut egui::Ui, snapshot: &EngineSnapshot) {
        Panel::top("zenrpc_top_bar")
            .frame(
                Frame::new()
                    .fill(theme::BG_SURFACE)
                    .inner_margin(Margin::symmetric(theme::SPACE_XL as i8, 10)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // Compact segmented navigation tabs on the left.
                    Frame::new()
                        .fill(theme::BG_CANVAS)
                        .stroke(Stroke::new(1.0, theme::BORDER_HAIRLINE))
                        .corner_radius(CornerRadius::same(theme::CONTROL_RADIUS))
                        .inner_margin(Margin::same(2))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                for (tab, label) in [
                                    (ActiveTab::Activity, "Activity"),
                                    (ActiveTab::Mappings, "Mappings"),
                                    (ActiveTab::Settings, "Settings"),
                                ] {
                                    if theme::segmented_item(ui, label, self.active_tab == tab)
                                        .clicked()
                                    {
                                        self.active_tab = tab;
                                    }
                                }
                            });
                        });

                    // Quiet status dot + text and optional lock indicator on the right.
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = theme::SPACE_SM;

                        if snapshot.locked {
                            ui.label(
                                RichText::new("Locked")
                                    .font(theme::semibold_font(12.0))
                                    .color(theme::STATUS_RED),
                            );
                            ui.add_space(theme::SPACE_XS);
                        }

                        if snapshot.private_mode {
                            ui.label(
                                RichText::new("Private")
                                    .font(theme::semibold_font(12.0))
                                    .color(theme::STATUS_AMBER),
                            );
                            ui.add_space(theme::SPACE_XS);
                        }

                        if snapshot.manual_mode && !snapshot.private_mode {
                            ui.label(
                                RichText::new("Custom")
                                    .font(theme::semibold_font(12.0))
                                    .color(theme::ACCENT_BLURPLE),
                            );
                            ui.add_space(theme::SPACE_XS);
                        }

                        let (status_color, status_text) = status_indicator(snapshot.status);
                        ui.label(
                            RichText::new(status_text)
                                .font(theme::regular_font(12.5))
                                .color(theme::TEXT_SECONDARY),
                        );
                        theme::status_dot(ui, status_color);
                    });
                });
            });

        // 1px bottom hairline separating top bar from canvas.
        let rect = ui.max_rect();
        let y = ui.cursor().top();
        ui.painter()
            .hline(rect.x_range(), y, Stroke::new(1.0, theme::BORDER_HAIRLINE));
    }
}

impl eframe::App for ZenRpcApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(tray) = self.tray.as_mut() {
            tray.poll_events();
            let snap = self.engine.snapshot();
            tray.sync_from_snapshot(&snap);
        }

        while let Ok(cmd) = self.ui_rx.try_recv() {
            match cmd {
                UiCommand::ShowWindow => {
                    self.visible = true;
                    self.hide_enforce_ticks = 0;
                    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                    crate::platform::restore_and_focus_own_window("ZenRPC");
                    ctx.request_repaint();
                }
                UiCommand::Quit => {
                    self.quitting = true;
                    self.send_shutdown_once();
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }

        // Enforce hidden state for the first few ticks after `--minimized` startup (or hiding to
        // tray) on Windows, where `eframe`/`winit` may make the native viewport visible after frame 0.
        if !self.visible && self.hide_enforce_ticks > 0 {
            self.hide_enforce_ticks -= 1;
            if crate::platform::hide_own_window("ZenRPC") || self.hide_enforce_ticks == 11 {
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            }
        }

        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            if self.config.minimize_to_tray && self.tray.is_some() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                self.visible = false;
                self.hide_enforce_ticks = 4;
            } else {
                self.quitting = true;
                self.send_shutdown_once();
            }
        }

        let delay = if !self.visible {
            HIDDEN_POLL_INTERVAL
        } else if self.active_tab == ActiveTab::Mappings
            && self.mappings_state.has_pending_debounce()
        {
            DEBOUNCE_POLL_INTERVAL
        } else {
            VISIBLE_REPAINT_INTERVAL
        };
        ctx.request_repaint_after(delay);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Skip UI layout/rendering completely while hidden in the system tray.
        if !self.visible {
            return;
        }

        let snapshot = self.engine.snapshot();
        let reload_completed = snapshot.reload_seq != self.last_reload_seq;
        if reload_completed {
            self.last_reload_seq = snapshot.reload_seq;
        }

        if snapshot.config_version != self.last_config_version {
            let delta = snapshot
                .config_version
                .saturating_sub(self.last_config_version);
            self.last_config_version = snapshot.config_version;
            if self.pending_self_config_updates >= delta {
                self.pending_self_config_updates -= delta;
            } else {
                self.pending_self_config_updates = 0;
                match load_config(&self.config_path) {
                    Ok(fresh) => {
                        self.catalog = MappingCatalog::with_title_rules_and_builtins(
                            &fresh.custom_mappings,
                            &fresh.title_rules,
                            fresh.use_builtin_title_rules,
                        );
                        self.catalog_revision = self.catalog_revision.saturating_add(1);
                        self.settings_form = SettingsForm::from_config_with_autostart(
                            &fresh,
                            crate::platform::is_autostart_enabled(),
                        );
                        self.config = fresh;
                        self.startup_config_warning = None;
                        self.icons.invalidate_all();
                        self.mappings_state.clear_feedback();
                        if self.pending_manual_reload {
                            self.dashboard_note =
                                Some(("Configuration reloaded.".to_string(), false));
                            self.pending_manual_reload = false;
                        }
                    }
                    Err(err) => {
                        if self.pending_manual_reload {
                            self.dashboard_note = Some((format!("Reload failed: {err}"), true));
                            self.pending_manual_reload = false;
                        }
                    }
                }
            }
        } else if reload_completed && self.pending_manual_reload {
            // Engine finished handling ReloadConfig without advancing config_version (reload failed).
            self.pending_manual_reload = false;
        }

        self.render_top_bar(ui, &snapshot);

        // Persistent corrupt-config banner visible across all tabs until fixed and reloaded.
        if let Some(warning) = &self.startup_config_warning {
            Panel::top("zenrpc_startup_warning")
                .frame(
                    Frame::new()
                        .fill(Color32::from_rgb(0x2B, 0x1A, 0x1D))
                        .inner_margin(Margin::symmetric(theme::SPACE_XL as i8, 8)),
                )
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(warning)
                                .font(theme::regular_font(12.0))
                                .color(theme::STATUS_RED),
                        )
                        .wrap(),
                    );
                });
        }

        CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(theme::BG_CANVAS)
                    .inner_margin(Margin::same(theme::SPACE_XL as i8)),
            )
            .show(ui, |ui| match self.active_tab {
                ActiveTab::Activity => {
                    let now_unix = current_unix_timestamp();
                    if let Some(action) = dashboard::show(
                        ui,
                        &snapshot,
                        &mut self.icons,
                        now_unix,
                        self.dashboard_note.as_ref(),
                    ) {
                        match action {
                            DashboardAction::ToggleRpc => {
                                self.dashboard_note = None;
                                let _ = self.engine.send(EngineCommand::ToggleRpc);
                            }
                            DashboardAction::ToggleLock => {
                                self.dashboard_note = None;
                                let _ = self.engine.send(EngineCommand::ToggleLock);
                            }
                            DashboardAction::TogglePrivateMode => {
                                self.dashboard_note = None;
                                let _ = self.engine.send(EngineCommand::TogglePrivateMode);
                            }
                            DashboardAction::OpenCustomStatus => {
                                self.dashboard_note = None;
                                let prefill = snapshot
                                    .manual_mode
                                    .then_some(self.last_manual_status.as_ref())
                                    .flatten();
                                self.custom_status_modal =
                                    Some(CustomStatusModalState::from_manual(prefill));
                            }
                            DashboardAction::ClearCustomStatus => {
                                self.dashboard_note = None;
                                self.last_manual_status = None;
                                let _ = self.engine.send(EngineCommand::SetManualStatus(None));
                            }
                            DashboardAction::ReloadConfig => {
                                self.pending_manual_reload = true;
                                self.dashboard_note = None;
                                let _ = self.engine.send(EngineCommand::ReloadConfig);
                            }
                            DashboardAction::HideToTray => {
                                if self.tray.is_some() {
                                    self.visible = false;
                                    ui.ctx().send_viewport_cmd(ViewportCommand::Visible(false));
                                } else {
                                    self.quitting = true;
                                    self.send_shutdown_once();
                                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                                }
                            }
                            DashboardAction::OpenSettings => {
                                self.active_tab = ActiveTab::Settings;
                            }
                        }
                    }
                }
                ActiveTab::Mappings => {
                    if let Some(next_cfg) = self.mappings_state.show(
                        ui,
                        &self.config,
                        &self.config_path,
                        &self.catalog,
                        self.catalog_revision,
                        self.startup_config_warning.is_some(),
                        &mut self.icons,
                    ) {
                        self.apply_mappings_config(next_cfg);
                    }
                }
                ActiveTab::Settings => {
                    if let Some(next_cfg) = self.settings_form.show(
                        ui,
                        &self.config,
                        &self.config_path,
                        self.custom_config_override.as_deref(),
                        self.startup_config_warning.is_some(),
                        snapshot.current_process.as_deref(),
                    ) {
                        self.apply_settings_config(next_cfg);
                    }
                }
            });

        if let Some(modal_form) = self.custom_status_modal.as_mut()
            && let Some(outcome) =
                show_custom_status_modal(ui.ctx(), modal_form, snapshot.manual_mode)
        {
            match outcome {
                CustomStatusModalResult::Apply(manual) => {
                    self.last_manual_status = Some(manual.clone());
                    let _ = self
                        .engine
                        .send(EngineCommand::SetManualStatus(Some(manual)));
                    self.custom_status_modal = None;
                }
                CustomStatusModalResult::Clear => {
                    self.last_manual_status = None;
                    let _ = self.engine.send(EngineCommand::SetManualStatus(None));
                    self.custom_status_modal = None;
                }
                CustomStatusModalResult::Cancel => {
                    self.custom_status_modal = None;
                }
            }
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        theme::BG_CANVAS.to_normalized_gamma_f32()
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Ok(mut guard) = self.repaint_slot.lock() {
            *guard = None;
        }
        self.tray = None;
        self.send_shutdown_once();
    }
}

fn status_indicator(status: ConnectionStatus) -> (Color32, &'static str) {
    match status {
        ConnectionStatus::Connected => (theme::STATUS_EMERALD, "Connected"),
        ConnectionStatus::Reconnecting => (theme::STATUS_AMBER, "Reconnecting"),
        ConnectionStatus::Paused => (theme::STATUS_AMBER, "Paused"),
        ConnectionStatus::Unconfigured => (theme::STATUS_AMBER, "Client ID needed"),
        ConnectionStatus::Disconnected => (theme::TEXT_MUTED, "Disconnected"),
    }
}

fn current_unix_timestamp() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
