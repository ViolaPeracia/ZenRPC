//! Settings tab: hairline-separated Discord, Behavior, and Window & startup controls.

use std::fs;
use std::path::Path;

use egui::{
    Align, Align2, Label, Layout, RichText, ScrollArea, TextEdit, Ui, Vec2,
    scroll_area::ScrollBarVisibility,
};

use crate::config::{
    AppConfig, DEFAULT_PRIVATE_STATUS_TEXT, MAX_INTERVAL_SECS, MIN_IDLE_TIMEOUT_SECS,
    MIN_RECONNECT_DELAY_SECS, MIN_UPDATE_INTERVAL_SECS, PLACEHOLDER_CLIENT_ID,
    icons_dir_for_config, is_valid_discord_client_id, logs_dir_for_config, normalize_process_list,
};
use crate::gui::dashboard::DISCORD_DEVELOPER_PORTAL_URL;
use crate::gui::icons::export_embedded_art_assets;
use crate::gui::{save_config_safely, theme, verify_config_not_corrupt};
use crate::mappings::normalize_lookup_key;
use crate::platform;
use crate::rpc::{DISCORD_MAX_FIELD_BYTES, DISCORD_MIN_FIELD_CHARS};

/// Treats the legacy Python placeholder (`YOUR_CLIENT_ID_HERE`) as an empty Client ID
/// so migrated users can save other Settings without hitting validation errors.
fn normalize_client_id_input(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed == PLACEHOLDER_CLIENT_ID {
        ""
    } else {
        trimmed
    }
}

/// Abstraction over OS autostart persistence so Settings save + Registry rollback flows
/// can be unit-tested offline without mutating the real Windows Registry.
pub trait AutostartBackend {
    fn read_command(&self) -> Option<String>;
    fn desired_command(&self, custom_config: Option<&Path>) -> Option<String>;
    fn apply(&mut self, enabled: bool, custom_config: Option<&Path>) -> Result<(), String>;
    fn restore(&mut self, previous: Option<&str>) -> Result<(), String>;
    fn is_enabled(&self) -> bool;
}

struct SystemAutostartBackend;

impl AutostartBackend for SystemAutostartBackend {
    fn read_command(&self) -> Option<String> {
        platform::read_autostart_command()
    }

    fn desired_command(&self, custom_config: Option<&Path>) -> Option<String> {
        std::env::current_exe()
            .ok()
            .map(|exe| platform::format_autostart_command(&exe, custom_config))
    }

    fn apply(&mut self, enabled: bool, custom_config: Option<&Path>) -> Result<(), String> {
        let exe_path = std::env::current_exe()
            .map_err(|err| format!("could not resolve executable path: {err}"))?;
        platform::set_autostart(enabled, &exe_path, custom_config)
    }

    fn restore(&mut self, previous: Option<&str>) -> Result<(), String> {
        platform::restore_autostart_command(previous)
    }

    fn is_enabled(&self) -> bool {
        platform::is_autostart_enabled()
    }
}

/// Outcome of persisting validated settings together with OS autostart synchronization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsSaveOutcome {
    pub saved_config: Option<AppConfig>,
    pub effective_autostart: bool,
    pub message: String,
    pub is_error: bool,
}

/// Persists `next_cfg` safely while coordinating Windows Registry autostart updates and rollback.
///
/// - Refuses to save while `startup_config_blocked` is true (prevents overwriting a repaired file
///   with in-memory defaults before the user clicks Reload config).
/// - Verifies `config_path` is not corrupt JSON before touching the Registry.
/// - Rolls back the previous Registry value (and surfaces a warning if rollback fails) if saving
///   `config.json` fails.
pub fn persist_settings_with_autostart<F>(
    mut next_cfg: AppConfig,
    config_path: &Path,
    custom_config_override: Option<&Path>,
    startup_config_blocked: bool,
    backend: &mut dyn AutostartBackend,
    save_fn: F,
) -> SettingsSaveOutcome
where
    F: FnOnce(&AppConfig, &Path) -> Result<(), String>,
{
    if startup_config_blocked {
        return SettingsSaveOutcome {
            saved_config: None,
            effective_autostart: backend.is_enabled(),
            message: "Configuration failed to load on startup. Click Reload config on the Activity tab first to load your repaired config.json before saving.".to_string(),
            is_error: true,
        };
    }

    if let Err(err) = verify_config_not_corrupt(config_path) {
        return SettingsSaveOutcome {
            saved_config: None,
            effective_autostart: backend.is_enabled(),
            message: err,
            is_error: true,
        };
    }

    let prev_registry_cmd = backend.read_command();
    let desired_cmd = backend.desired_command(custom_config_override);
    let needs_registry_update = if next_cfg.start_on_login {
        desired_cmd
            .as_deref()
            .is_none_or(|desired| prev_registry_cmd.as_deref() != Some(desired))
    } else {
        prev_registry_cmd.is_some()
    };

    let mut registry_modified = false;
    let autostart_warning = if needs_registry_update {
        match backend.apply(next_cfg.start_on_login, custom_config_override) {
            Ok(()) => {
                registry_modified = true;
                None
            }
            Err(warn) => {
                next_cfg.start_on_login = backend.is_enabled();
                Some(warn)
            }
        }
    } else {
        None
    };

    match save_fn(&next_cfg, config_path) {
        Ok(()) => {
            let effective_autostart = next_cfg.start_on_login;
            let (message, is_error) = match autostart_warning {
                Some(warn) => (
                    format!("Settings saved, but autostart failed: {warn}"),
                    true,
                ),
                None => ("Settings saved.".to_string(), false),
            };
            SettingsSaveOutcome {
                saved_config: Some(next_cfg),
                effective_autostart,
                message,
                is_error,
            }
        }
        Err(err) => {
            let mut msg = err;
            if registry_modified
                && let Err(rollback_err) = backend.restore(prev_registry_cmd.as_deref())
            {
                tracing::warn!(
                    error = %rollback_err,
                    "failed to roll back Windows autostart Registry value after config save error"
                );
                msg = format!(
                    "{msg} Warning: could not revert Start with Windows in Registry ({rollback_err})."
                );
            }
            SettingsSaveOutcome {
                saved_config: None,
                effective_autostart: backend.is_enabled(),
                message: msg,
                is_error: true,
            }
        }
    }
}

/// Editable form backing the Settings tab.
#[derive(Debug, Clone)]
pub struct SettingsForm {
    pub client_id: String,
    pub update_interval_text: String,
    pub reconnect_delay_text: String,
    pub clear_on_idle: bool,
    pub show_window_title: bool,
    pub idle_timeout_text: String,
    pub private_status_text: String,
    pub exclude_processes: Vec<String>,
    pub exclude_input: String,
    pub minimize_to_tray: bool,
    pub start_on_login: bool,
    pub log_to_file: bool,
    saved_autostart: bool,
    feedback: Option<(String, bool)>,
}

impl SettingsForm {
    /// Initializes form fields from an active [`AppConfig`], optionally syncing
    /// `start_on_login` with the actual OS autostart registry state.
    pub fn from_config(cfg: &AppConfig) -> Self {
        Self::from_config_with_autostart(cfg, cfg.start_on_login)
    }

    /// Initializes form fields from an active [`AppConfig`] with an explicit OS autostart state.
    pub fn from_config_with_autostart(cfg: &AppConfig, start_on_login: bool) -> Self {
        Self {
            client_id: normalize_client_id_input(&cfg.client_id).to_string(),
            update_interval_text: cfg.update_interval.to_string(),
            reconnect_delay_text: cfg.reconnect_delay.to_string(),
            clear_on_idle: cfg.clear_on_idle,
            show_window_title: cfg.show_window_title,
            idle_timeout_text: cfg.idle_timeout_secs.to_string(),
            private_status_text: cfg.private_status_text.clone(),
            exclude_processes: normalize_process_list(&cfg.exclude_processes),
            exclude_input: String::new(),
            minimize_to_tray: cfg.minimize_to_tray,
            start_on_login,
            log_to_file: cfg.log_to_file,
            saved_autostart: start_on_login,
            feedback: None,
        }
    }

    /// Normalizes `raw` and appends it to `exclude_processes` if non-empty and not already present.
    pub fn add_excluded_process(&mut self, raw: &str) -> bool {
        let key = normalize_lookup_key(raw);
        if key.is_empty() || self.exclude_processes.iter().any(|entry| entry == &key) {
            return false;
        }
        self.exclude_processes.push(key);
        true
    }

    /// Removes the excluded process entry at `index` if present.
    pub fn remove_excluded_process(&mut self, index: usize) {
        if index < self.exclude_processes.len() {
            self.exclude_processes.remove(index);
        }
    }

    /// Returns `true` when any editable field differs from `current_config` or saved autostart state.
    pub fn has_unsaved_changes(&self, current_config: &AppConfig) -> bool {
        let form_private = normalized_private_status_preview(&self.private_status_text);
        let cfg_private = normalized_private_status_preview(&current_config.private_status_text);

        normalize_client_id_input(&self.client_id)
            != normalize_client_id_input(&current_config.client_id)
            || self.update_interval_text.trim() != current_config.update_interval.to_string()
            || self.reconnect_delay_text.trim() != current_config.reconnect_delay.to_string()
            || self.clear_on_idle != current_config.clear_on_idle
            || self.show_window_title != current_config.show_window_title
            || self.idle_timeout_text.trim() != current_config.idle_timeout_secs.to_string()
            || form_private != cfg_private
            || normalize_process_list(&self.exclude_processes)
                != normalize_process_list(&current_config.exclude_processes)
            || self.minimize_to_tray != current_config.minimize_to_tray
            || self.start_on_login != self.saved_autostart
            || self.log_to_file != current_config.log_to_file
    }

    /// Validates form fields and builds an updated [`AppConfig`], preserving values > 120s
    /// up to [`MAX_INTERVAL_SECS`].
    pub fn parse_and_validate(&self, base: &AppConfig) -> Result<AppConfig, String> {
        let trimmed_client_id = normalize_client_id_input(&self.client_id);
        if !trimmed_client_id.is_empty() && !is_valid_discord_client_id(trimmed_client_id) {
            return Err(
                "Client ID must be a 17–20 digit Application ID from Discord Developer Portal (or leave blank)."
                    .to_string(),
            );
        }

        let update_interval = self
            .update_interval_text
            .trim()
            .parse::<u64>()
            .map_err(|_| "Update interval must be a whole number of seconds.".to_string())?;
        if update_interval < MIN_UPDATE_INTERVAL_SECS {
            return Err(format!(
                "Update interval must be at least {MIN_UPDATE_INTERVAL_SECS} seconds (Discord rate limit)."
            ));
        }
        if update_interval > MAX_INTERVAL_SECS {
            return Err(format!(
                "Update interval must be at most {MAX_INTERVAL_SECS} seconds (24 hours)."
            ));
        }

        let reconnect_delay = self
            .reconnect_delay_text
            .trim()
            .parse::<u64>()
            .map_err(|_| "Reconnect delay must be a whole number of seconds.".to_string())?;
        if reconnect_delay < MIN_RECONNECT_DELAY_SECS {
            return Err(format!(
                "Reconnect delay must be at least {MIN_RECONNECT_DELAY_SECS} seconds."
            ));
        }
        if reconnect_delay > MAX_INTERVAL_SECS {
            return Err(format!(
                "Reconnect delay must be at most {MAX_INTERVAL_SECS} seconds (24 hours)."
            ));
        }

        let idle_timeout_secs = self
            .idle_timeout_text
            .trim()
            .parse::<u64>()
            .map_err(|_| "Idle timeout must be a whole number of seconds.".to_string())?;
        if idle_timeout_secs > 0 && idle_timeout_secs < MIN_IDLE_TIMEOUT_SECS {
            return Err(format!(
                "Idle timeout must be 0 (disabled) or at least {MIN_IDLE_TIMEOUT_SECS} seconds."
            ));
        }
        if idle_timeout_secs > MAX_INTERVAL_SECS {
            return Err(format!(
                "Idle timeout must be at most {MAX_INTERVAL_SECS} seconds (24 hours)."
            ));
        }

        let trimmed_private = self.private_status_text.trim();
        let private_status_text = if trimmed_private.is_empty() {
            DEFAULT_PRIVATE_STATUS_TEXT.to_string()
        } else if trimmed_private.chars().count() < DISCORD_MIN_FIELD_CHARS {
            return Err(format!(
                "Private mode status must be at least {DISCORD_MIN_FIELD_CHARS} characters (or leave blank for default)."
            ));
        } else if trimmed_private.len() > DISCORD_MAX_FIELD_BYTES {
            return Err(format!(
                "Private mode status must be at most {DISCORD_MAX_FIELD_BYTES} bytes."
            ));
        } else {
            trimmed_private.to_string()
        };

        let exclude_processes = normalize_process_list(&self.exclude_processes);

        Ok(AppConfig {
            client_id: trimmed_client_id.to_string(),
            update_interval,
            reconnect_delay,
            show_window_title: self.show_window_title,
            clear_on_idle: self.clear_on_idle,
            minimize_to_tray: self.minimize_to_tray,
            start_on_login: self.start_on_login,
            log_to_file: self.log_to_file,
            idle_timeout_secs,
            private_status_text,
            exclude_processes,
            ..base.clone()
        })
    }

    /// Renders the Settings tab with a scrollable form body and a sticky bottom action footer.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        current_config: &AppConfig,
        config_path: &Path,
        custom_config_override: Option<&Path>,
        startup_config_blocked: bool,
        active_process: Option<&str>,
    ) -> Option<AppConfig> {
        let mut updated_config = None;
        let mut edited = false;

        // Reserve space at the bottom so Save changes and feedback stay visible at all window sizes.
        let footer_reserve = 74.0;
        let scroll_max_height = (ui.available_height() - footer_reserve).max(140.0);

        ScrollArea::vertical()
            .id_salt("zenrpc_settings_body")
            .max_height(scroll_max_height)
            .auto_shrink([false, false])
            .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
            .show(ui, |ui| {
                // Section 1: Discord
                section_heading(ui, "Discord");
                ui.add_space(theme::SPACE_SM);

                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Client ID")
                                .font(theme::regular_font(13.0))
                                .color(theme::TEXT_PRIMARY),
                        );
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = theme::SPACE_XS;
                            ui.label(
                                RichText::new("17–20 digit Application ID from")
                                    .font(theme::regular_font(11.5))
                                    .color(theme::TEXT_MUTED),
                            );
                            if theme::quiet_link_button(
                                ui,
                                "Discord Developer Portal",
                                theme::ACCENT_BLURPLE,
                            )
                            .clicked()
                                && let Err(err) =
                                    platform::open_https_url(DISCORD_DEVELOPER_PORTAL_URL)
                            {
                                self.feedback = Some((err, true));
                            }
                        });
                    });

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                TextEdit::singleline(&mut self.client_id)
                                    .hint_text("e.g. 123456789012345678")
                                    .desired_width(250.0)
                                    .min_size(Vec2::new(250.0, theme::CONTROL_HEIGHT))
                                    .align(Align2::LEFT_CENTER),
                            )
                            .changed()
                        {
                            edited = true;
                        }
                    });
                });
                ui.add_space(theme::SPACE_MD);

                setting_row(
                    ui,
                    "Update interval (seconds)",
                    Some("Minimum 15 seconds (Discord rate limit)"),
                    |ui| {
                        if ui
                            .add(
                                TextEdit::singleline(&mut self.update_interval_text)
                                    .desired_width(112.0)
                                    .min_size(Vec2::new(112.0, theme::CONTROL_HEIGHT))
                                    .align(Align2::LEFT_CENTER),
                            )
                            .changed()
                        {
                            edited = true;
                        }
                    },
                );
                ui.add_space(theme::SPACE_MD);

                setting_row(
                    ui,
                    "Reconnect delay (seconds)",
                    Some("Minimum 5 seconds"),
                    |ui| {
                        if ui
                            .add(
                                TextEdit::singleline(&mut self.reconnect_delay_text)
                                    .desired_width(112.0)
                                    .min_size(Vec2::new(112.0, theme::CONTROL_HEIGHT))
                                    .align(Align2::LEFT_CENTER),
                            )
                            .changed()
                        {
                            edited = true;
                        }
                    },
                );
                ui.add_space(theme::SPACE_MD);

                setting_row(
                    ui,
                    "Discord art assets",
                    Some("Export built-in 512×512 PNGs to upload in Discord Developer Portal."),
                    |ui| {
                        if theme::secondary_button(ui, "Export art assets").clicked() {
                            let config_dir = config_path
                                .parent()
                                .filter(|p| !p.as_os_str().is_empty())
                                .unwrap_or_else(|| Path::new("."));
                            let export_dir = config_dir.join("discord_art_assets");
                            match export_embedded_art_assets(&export_dir) {
                                Ok(count) => {
                                    if let Err(err) = platform::open_path_externally(&export_dir) {
                                        self.feedback = Some((
                                            format!(
                                                "Exported {count} PNGs to discord_art_assets/, but could not open folder: {err}"
                                            ),
                                            true,
                                        ));
                                    } else {
                                        self.feedback = Some((
                                            format!(
                                                "Exported {count} PNGs to discord_art_assets/."
                                            ),
                                            false,
                                        ));
                                    }
                                }
                                Err(err) => {
                                    self.feedback =
                                        Some((format!("Could not export art assets: {err}"), true));
                                }
                            }
                        }
                    },
                );

                ui.add_space(theme::SPACE_MD);
                theme::hairline_divider(ui);
                ui.add_space(theme::SPACE_MD);

                // Section 2: Behavior
                section_heading(ui, "Behavior");
                ui.add_space(theme::SPACE_SM);

                if toggle_row(ui, "Clear presence when idle", &mut self.clear_on_idle) {
                    edited = true;
                }
                ui.add_space(theme::SPACE_SM);
                if toggle_row(ui, "Show active window title", &mut self.show_window_title) {
                    edited = true;
                }
                ui.add_space(theme::SPACE_SM);
                setting_row(
                    ui,
                    "Idle timeout (seconds)",
                    Some("Clear presence after inactivity (0 to disable, min 60s)."),
                    |ui| {
                        if ui
                            .add(
                                TextEdit::singleline(&mut self.idle_timeout_text)
                                    .desired_width(112.0)
                                    .min_size(Vec2::new(112.0, theme::CONTROL_HEIGHT))
                                    .align(Align2::LEFT_CENTER),
                            )
                            .changed()
                        {
                            edited = true;
                        }
                    },
                );

                ui.add_space(theme::SPACE_MD);
                theme::hairline_divider(ui);
                ui.add_space(theme::SPACE_MD);

                // Section 3: Privacy
                section_heading(ui, "Privacy");
                ui.add_space(theme::SPACE_SM);

                setting_row(
                    ui,
                    "Private mode status",
                    Some("Shown on Discord while Private mode is active (2–128 bytes)."),
                    |ui| {
                        if ui
                            .add(
                                TextEdit::singleline(&mut self.private_status_text)
                                    .hint_text(DEFAULT_PRIVATE_STATUS_TEXT)
                                    .desired_width(250.0)
                                    .min_size(Vec2::new(250.0, theme::CONTROL_HEIGHT))
                                    .align(Align2::LEFT_CENTER),
                            )
                            .changed()
                        {
                            edited = true;
                        }
                    },
                );
                ui.add_space(theme::SPACE_MD);

                ui.label(
                    RichText::new("Excluded processes")
                        .font(theme::regular_font(13.0))
                        .color(theme::TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new(
                        "Never broadcast Discord presence when these processes are focused.",
                    )
                    .font(theme::regular_font(11.5))
                    .color(theme::TEXT_MUTED),
                );
                ui.add_space(theme::SPACE_XS);

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::SPACE_SM;
                    let buttons_w = 170.0;
                    let input_w = (ui.available_width() - buttons_w).max(160.0);
                    let input_resp = ui.add(
                        TextEdit::singleline(&mut self.exclude_input)
                            .hint_text("e.g. 1password.exe or keepassxc")
                            .desired_width(input_w)
                            .min_size(Vec2::new(input_w, theme::CONTROL_HEIGHT))
                            .align(Align2::LEFT_CENTER),
                    );
                    let enter_pressed =
                        input_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let can_add = !normalize_lookup_key(&self.exclude_input).is_empty();
                    let add_clicked = ui
                        .add_enabled_ui(can_add, |ui| theme::secondary_button(ui, "Add"))
                        .inner
                        .clicked();
                    if (add_clicked || (enter_pressed && can_add))
                        && let Some(raw) = Some(self.exclude_input.clone())
                    {
                        if self.add_excluded_process(&raw) {
                            edited = true;
                        }
                        self.exclude_input.clear();
                    }

                    let active_proc = active_process.map(str::trim).filter(|p| !p.is_empty());
                    if ui
                        .add_enabled_ui(active_proc.is_some(), |ui| {
                            theme::secondary_button(ui, "Add active")
                        })
                        .inner
                        .clicked()
                        && let Some(proc_name) = active_proc
                        && self.add_excluded_process(proc_name)
                    {
                        edited = true;
                    }
                });

                if !self.exclude_processes.is_empty() {
                    ui.add_space(theme::SPACE_SM);
                    let mut remove_idx: Option<usize> = None;
                    for (idx, proc_name) in self.exclude_processes.iter().enumerate() {
                        if idx > 0 {
                            theme::hairline_divider(ui);
                        }
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(proc_name)
                                    .font(theme::regular_font(12.5))
                                    .color(theme::TEXT_SECONDARY),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if theme::quiet_link_button(ui, "Remove", theme::STATUS_RED)
                                    .clicked()
                                {
                                    remove_idx = Some(idx);
                                }
                            });
                        });
                    }
                    if let Some(idx) = remove_idx {
                        self.remove_excluded_process(idx);
                        edited = true;
                    }
                }

                ui.add_space(theme::SPACE_MD);
                theme::hairline_divider(ui);
                ui.add_space(theme::SPACE_MD);

                // Section 4: Window & startup
                section_heading(ui, "Window & startup");
                ui.add_space(theme::SPACE_SM);

                if toggle_row(ui, "Hide to tray on close", &mut self.minimize_to_tray) {
                    edited = true;
                }
                ui.add_space(theme::SPACE_SM);
                if toggle_row(ui, "Start with Windows", &mut self.start_on_login) {
                    edited = true;
                }
                ui.add_space(theme::SPACE_SM);
                setting_row(
                    ui,
                    "Write rotating log file",
                    Some("Applies on next launch (max 1 MB, 2 backups)."),
                    |ui| {
                        if theme::toggle_switch(
                            ui,
                            "Write rotating log file",
                            &mut self.log_to_file,
                        )
                        .changed()
                        {
                            edited = true;
                        }
                    },
                );
                ui.add_space(theme::SPACE_SM);
            });

        if edited {
            self.feedback = None;
        }

        ui.add_space(theme::SPACE_SM);
        theme::hairline_divider(ui);
        ui.add_space(theme::SPACE_SM);

        // Sticky footer: always-visible Save changes button + unsaved/feedback status + folder links.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme::SPACE_MD;

            if theme::primary_button(ui, "Save changes").clicked() {
                match self.parse_and_validate(current_config) {
                    Ok(next_cfg) => {
                        let mut backend = SystemAutostartBackend;
                        let outcome = persist_settings_with_autostart(
                            next_cfg,
                            config_path,
                            custom_config_override,
                            startup_config_blocked,
                            &mut backend,
                            save_config_safely,
                        );
                        self.start_on_login = outcome.effective_autostart;
                        self.saved_autostart = outcome.effective_autostart;
                        self.feedback = Some((outcome.message, outcome.is_error));
                        if let Some(saved) = outcome.saved_config {
                            self.client_id = saved.client_id.clone();
                            self.update_interval_text = saved.update_interval.to_string();
                            self.reconnect_delay_text = saved.reconnect_delay.to_string();
                            self.idle_timeout_text = saved.idle_timeout_secs.to_string();
                            self.private_status_text = saved.private_status_text.clone();
                            self.exclude_processes = saved.exclude_processes.clone();
                            self.log_to_file = saved.log_to_file;
                            updated_config = Some(saved);
                        }
                    }
                    Err(err) => {
                        self.feedback = Some((err, true));
                    }
                }
            }

            if self.feedback.is_none() && self.has_unsaved_changes(current_config) {
                ui.label(
                    RichText::new("Unsaved changes")
                        .font(theme::regular_font(12.0))
                        .color(theme::STATUS_AMBER),
                );
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = theme::SPACE_MD;

                let logs_dir = logs_dir_for_config(config_path);
                open_folder_link(
                    ui,
                    "Open logs folder",
                    "logs folder",
                    &logs_dir,
                    &mut self.feedback,
                );

                let icons_dir = icons_dir_for_config(config_path);
                open_folder_link(
                    ui,
                    "Open icons folder",
                    "icons folder",
                    &icons_dir,
                    &mut self.feedback,
                );

                let config_dir = config_path
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."));
                open_folder_link(
                    ui,
                    "Open config folder",
                    "config folder",
                    config_dir,
                    &mut self.feedback,
                );
            });
        });

        if let Some((msg, is_error)) = &self.feedback {
            ui.add_space(theme::SPACE_XS);
            let color = if *is_error {
                theme::STATUS_RED
            } else {
                theme::STATUS_EMERALD
            };
            ui.add(
                Label::new(
                    RichText::new(msg)
                        .font(theme::regular_font(12.0))
                        .color(color),
                )
                .wrap(),
            );
        }

        updated_config
    }
}

fn open_folder_link(
    ui: &mut Ui,
    label: &str,
    folder_name: &str,
    dir: &Path,
    feedback: &mut Option<(String, bool)>,
) {
    if theme::quiet_link_button(ui, label, theme::TEXT_SECONDARY).clicked() {
        if let Err(err) = fs::create_dir_all(dir) {
            *feedback = Some((format!("Could not create {folder_name}: {err}"), true));
        } else if let Err(err) = platform::open_path_externally(dir) {
            *feedback = Some((format!("Could not open {folder_name}: {err}"), true));
        }
    }
}

fn normalized_private_status_preview(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        DEFAULT_PRIVATE_STATUS_TEXT
    } else {
        trimmed
    }
}

fn section_heading(ui: &mut Ui, title: &str) {
    ui.label(
        RichText::new(title)
            .font(theme::semibold_font(15.0))
            .color(theme::TEXT_PRIMARY),
    );
}

fn setting_row(ui: &mut Ui, label: &str, helper: Option<&str>, control: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(
                RichText::new(label)
                    .font(theme::regular_font(13.0))
                    .color(theme::TEXT_PRIMARY),
            );
            if let Some(hint) = helper {
                ui.label(
                    RichText::new(hint)
                        .font(theme::regular_font(11.5))
                        .color(theme::TEXT_MUTED),
                );
            }
        });

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            control(ui);
        });
    });
}

fn toggle_row(ui: &mut Ui, label: &str, value: &mut bool) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(label)
                .font(theme::regular_font(13.0))
                .color(theme::TEXT_PRIMARY),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::toggle_switch(ui, label, value).changed() {
                changed = true;
            }
        });
    });
    changed
}
