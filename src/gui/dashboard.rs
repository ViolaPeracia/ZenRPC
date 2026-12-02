//! Activity tab: live Discord Presence Card and calm single-row action bar.

use egui::{
    Align, Align2, Id, Key, Label, Layout, Modal, RichText, ScrollArea, TextEdit, Ui, Vec2,
    scroll_area::ScrollBarVisibility,
};

use crate::config::{PresenceActivityType, PresenceButton};
use crate::engine::{ConnectionStatus, EngineSnapshot, ManualStatus};
use crate::gui::icons::IconStore;
use crate::gui::mappings::{activity_type_selector, button_rows_editor, validate_presence_buttons};
use crate::gui::theme;
use crate::mappings::sanitize_icon_key;
use crate::platform;
use crate::rpc::DISCORD_MIN_FIELD_CHARS;

/// Official Discord Developer Portal URL for creating/obtaining an Application Client ID.
pub const DISCORD_DEVELOPER_PORTAL_URL: &str = "https://discord.com/developers/applications";

/// User actions triggered from the Activity tab action bar or setup card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DashboardAction {
    ToggleRpc,
    ToggleLock,
    TogglePrivateMode,
    OpenCustomStatus,
    ClearCustomStatus,
    ReloadConfig,
    HideToTray,
    OpenSettings,
}

/// Editable state for the Activity tab Custom Status modal.
#[derive(Debug, Clone)]
pub struct CustomStatusModalState {
    pub name: String,
    pub detail: String,
    pub state: String,
    pub icon_key: String,
    pub activity_type: PresenceActivityType,
    pub button_rows: [(String, String); 2],
    pub error: Option<String>,
}

impl Default for CustomStatusModalState {
    fn default() -> Self {
        Self {
            name: String::new(),
            detail: String::new(),
            state: String::new(),
            icon_key: String::new(),
            activity_type: PresenceActivityType::Playing,
            button_rows: [
                (String::new(), String::new()),
                (String::new(), String::new()),
            ],
            error: None,
        }
    }
}

impl CustomStatusModalState {
    /// Pre-populates modal fields from an existing [`ManualStatus`] if one is active.
    pub fn from_manual(manual: Option<&ManualStatus>) -> Self {
        let Some(m) = manual else {
            return Self::default();
        };
        let mut button_rows = [
            (String::new(), String::new()),
            (String::new(), String::new()),
        ];
        for (idx, btn) in m.buttons.iter().take(2).enumerate() {
            button_rows[idx] = (btn.label.clone(), btn.url.clone());
        }
        Self {
            name: m.name.clone(),
            detail: m.detail.clone(),
            state: m.state.clone().unwrap_or_default(),
            icon_key: m.icon_key.clone().unwrap_or_default(),
            activity_type: m.activity_type,
            button_rows,
            error: None,
        }
    }
}

/// Validates and trims Custom Status inputs before sending [`ManualStatus`] to the engine.
pub fn validate_manual_status(
    name: &str,
    detail: &str,
    state: &str,
    icon_key: &str,
    activity_type: PresenceActivityType,
    buttons: &[PresenceButton],
) -> Result<ManualStatus, String> {
    let name = name.trim();
    let detail = detail.trim();
    let state = state.trim();
    let raw_icon = icon_key.trim();

    if name.is_empty() && detail.is_empty() {
        return Err("Enter a status title or activity detail.".to_string());
    }
    if !name.is_empty() && name.chars().count() < DISCORD_MIN_FIELD_CHARS {
        return Err(format!(
            "Status title must be at least {DISCORD_MIN_FIELD_CHARS} characters."
        ));
    }
    if !detail.is_empty() && detail.chars().count() < DISCORD_MIN_FIELD_CHARS {
        return Err(format!(
            "Activity detail must be at least {DISCORD_MIN_FIELD_CHARS} characters."
        ));
    }
    if !state.is_empty() && state.chars().count() < DISCORD_MIN_FIELD_CHARS {
        return Err(format!(
            "Secondary line must be at least {DISCORD_MIN_FIELD_CHARS} characters."
        ));
    }

    let icon_key = if raw_icon.is_empty() {
        None
    } else {
        Some(sanitize_icon_key(raw_icon).ok_or_else(|| {
            "Icon key must contain only letters, digits, underscores, or hyphens.".to_string()
        })?)
    };

    let validated_buttons = validate_presence_buttons(buttons)?;

    Ok(ManualStatus {
        name: name.to_string(),
        detail: detail.to_string(),
        state: (!state.is_empty()).then(|| state.to_string()),
        icon_key,
        activity_type,
        buttons: validated_buttons,
    })
}

/// Outcome returned by [`show_custom_status_modal`].
pub enum CustomStatusModalResult {
    Apply(ManualStatus),
    Clear,
    Cancel,
}

/// Renders the focused Custom Status modal (`Esc` cancels).
pub fn show_custom_status_modal(
    ctx: &egui::Context,
    form: &mut CustomStatusModalState,
    is_active: bool,
) -> Option<CustomStatusModalResult> {
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        return Some(CustomStatusModalResult::Cancel);
    }

    let mut result = None;
    let modal_resp = Modal::new(Id::unique("zenrpc_custom_status_modal"))
        .frame(theme::card_frame())
        .show(ctx, |ui| {
            ui.set_width(450.0);

            ui.label(
                RichText::new("Custom status")
                    .font(theme::semibold_font(15.0))
                    .color(theme::TEXT_PRIMARY),
            );
            ui.label(
                RichText::new("Override active window detection until cleared.")
                    .font(theme::regular_font(11.5))
                    .color(theme::TEXT_MUTED),
            );

            ui.add_space(theme::SPACE_SM);
            theme::hairline_divider(ui);
            ui.add_space(theme::SPACE_SM);

            ScrollArea::vertical()
                .id_salt("zenrpc_custom_status_body")
                .max_height(310.0)
                .auto_shrink([false, true])
                .scroll_bar_visibility(ScrollBarVisibility::VisibleWhenNeeded)
                .show(ui, |ui| {
                    let half_w = ((ui.available_width() - theme::SPACE_SM) * 0.5).max(140.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = theme::SPACE_SM;
                        ui.vertical(|ui| {
                            ui.set_width(half_w);
                            modal_label(ui, "Status title");
                            ui.add(
                                TextEdit::singleline(&mut form.name)
                                    .hint_text("e.g. Focus Session")
                                    .desired_width(half_w)
                                    .min_size(Vec2::new(half_w, theme::CONTROL_HEIGHT))
                                    .align(Align2::LEFT_CENTER),
                            );
                        });
                        ui.vertical(|ui| {
                            ui.set_width(half_w);
                            modal_label(ui, "Icon key (optional)");
                            ui.add(
                                TextEdit::singleline(&mut form.icon_key)
                                    .hint_text("e.g. spotify")
                                    .desired_width(half_w)
                                    .min_size(Vec2::new(half_w, theme::CONTROL_HEIGHT))
                                    .align(Align2::LEFT_CENTER),
                            );
                        });
                    });
                    ui.add_space(theme::SPACE_SM);

                    modal_label(ui, "Activity detail");
                    ui.add(
                        TextEdit::singleline(&mut form.detail)
                            .hint_text("e.g. Studying or working")
                            .desired_width(f32::INFINITY)
                            .min_size(Vec2::new(0.0, theme::CONTROL_HEIGHT))
                            .align(Align2::LEFT_CENTER),
                    );
                    ui.add_space(theme::SPACE_SM);

                    modal_label(ui, "Secondary line (optional)");
                    ui.add(
                        TextEdit::singleline(&mut form.state)
                            .hint_text("e.g. Taking a short break")
                            .desired_width(f32::INFINITY)
                            .min_size(Vec2::new(0.0, theme::CONTROL_HEIGHT))
                            .align(Align2::LEFT_CENTER),
                    );
                    ui.add_space(theme::SPACE_SM);

                    modal_label(ui, "Activity type");
                    activity_type_selector(ui, &mut form.activity_type);
                    ui.add_space(theme::SPACE_SM);

                    button_rows_editor(ui, &mut form.button_rows);
                });

            if let Some(err) = &form.error {
                ui.add_space(theme::SPACE_SM);
                ui.add(
                    Label::new(
                        RichText::new(err)
                            .font(theme::regular_font(12.0))
                            .color(theme::STATUS_RED),
                    )
                    .wrap(),
                );
            }

            ui.add_space(theme::SPACE_MD);
            theme::hairline_divider(ui);
            ui.add_space(theme::SPACE_SM);

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = theme::SPACE_SM;

                if theme::primary_button(ui, "Apply status").clicked() {
                    let buttons: Vec<PresenceButton> = form
                        .button_rows
                        .iter()
                        .map(|(label, url)| PresenceButton {
                            label: label.clone(),
                            url: url.clone(),
                        })
                        .collect();
                    match validate_manual_status(
                        &form.name,
                        &form.detail,
                        &form.state,
                        &form.icon_key,
                        form.activity_type,
                        &buttons,
                    ) {
                        Ok(manual) => result = Some(CustomStatusModalResult::Apply(manual)),
                        Err(err) => form.error = Some(err),
                    }
                }

                if is_active && theme::danger_button(ui, "Clear custom status").clicked() {
                    result = Some(CustomStatusModalResult::Clear);
                }

                if theme::secondary_button(ui, "Cancel").clicked() {
                    result = Some(CustomStatusModalResult::Cancel);
                }
            });
        });

    if modal_resp.should_close() && result.is_none() {
        result = Some(CustomStatusModalResult::Cancel);
    }

    result
}

fn modal_label(ui: &mut Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .font(theme::regular_font(12.0))
            .color(theme::TEXT_SECONDARY),
    );
    ui.add_space(theme::SPACE_XS);
}

/// Formats an elapsed session duration in seconds as `MM:SS` or `HH:MM:SS`.
pub fn format_elapsed_duration(elapsed_secs: u64) -> String {
    let hours = elapsed_secs / 3600;
    let minutes = (elapsed_secs % 3600) / 60;
    let seconds = elapsed_secs % 60;
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

/// Computes non-negative elapsed seconds from a Unix session start timestamp.
pub fn elapsed_secs_from_start(session_start_unix: Option<i64>, now_unix: i64) -> Option<u64> {
    let start = session_start_unix?;
    Some(now_unix.saturating_sub(start).max(0) as u64)
}

/// Renders the Activity tab (Discord Presence Card + calm single-row action bar).
pub fn show(
    ui: &mut Ui,
    snapshot: &EngineSnapshot,
    icons: &mut IconStore,
    now_unix: i64,
    status_note: Option<&(String, bool)>,
) -> Option<DashboardAction> {
    let mut action = None;

    let is_unconfigured = snapshot.rpc_enabled && snapshot.status == ConnectionStatus::Unconfigured;
    let is_private_active = snapshot.private_mode && snapshot.rpc_enabled && !is_unconfigured;

    theme::card_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());

        if is_unconfigured {
            ui.horizontal_top(|ui| {
                icons.paint_app_logo(ui, 64.0, 14);
                ui.add_space(theme::SPACE_LG);

                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = theme::SPACE_XS;
                    ui.label(
                        RichText::new("Discord Client ID required")
                            .font(theme::semibold_font(15.0))
                            .color(theme::TEXT_PRIMARY),
                    );
                    ui.add(
                        Label::new(
                            RichText::new(
                                "1. Open the Discord Developer Portal and create or select an application.\n2. Copy the 17–20 digit Application ID from General Information.\n3. Paste it in Settings and click Save changes.",
                            )
                            .font(theme::regular_font(12.5))
                            .color(theme::TEXT_SECONDARY),
                        )
                        .wrap(),
                    );
                    ui.add_space(theme::SPACE_SM);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = theme::SPACE_MD;
                        if theme::primary_button(ui, "Open Settings").clicked() {
                            action = Some(DashboardAction::OpenSettings);
                        }
                        if theme::quiet_link_button(
                            ui,
                            "Open Developer Portal",
                            theme::ACCENT_BLURPLE,
                        )
                        .clicked()
                        {
                            let _ = platform::open_https_url(DISCORD_DEVELOPER_PORTAL_URL);
                        }
                    });
                });
            });
        } else {
            ui.horizontal_top(|ui| {
                if is_private_active {
                    icons.paint_app_logo(ui, 72.0, 10);
                } else {
                    let icon_fallback = snapshot
                        .app_name
                        .as_deref()
                        .or(snapshot.current_process.as_deref())
                        .unwrap_or("ZenRPC");
                    icons.paint_icon(ui, 72.0, 10, snapshot.icon_key.as_deref(), icon_fallback);
                }

                ui.add_space(theme::SPACE_LG);

                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = theme::SPACE_XS;

                    let heading = primary_card_heading(snapshot);
                    ui.horizontal(|ui| {
                        if snapshot.rpc_enabled
                            && !is_private_active
                            && snapshot.app_name.is_some()
                            && let Some(verb) = activity_type_prefix(snapshot.activity_type)
                        {
                            ui.label(
                                RichText::new(verb)
                                    .font(theme::regular_font(12.0))
                                    .color(theme::TEXT_MUTED),
                            );
                        }

                        ui.add(
                            Label::new(
                                RichText::new(heading)
                                    .font(theme::semibold_font(15.0))
                                    .color(theme::TEXT_PRIMARY),
                            )
                            .truncate(),
                        );

                        if snapshot.manual_mode && !is_private_active {
                            ui.add_space(theme::SPACE_XS);
                            ui.label(
                                RichText::new("Custom")
                                    .font(theme::semibold_font(11.5))
                                    .color(theme::ACCENT_BLURPLE),
                            );
                            if theme::quiet_link_button(ui, "Clear", theme::TEXT_MUTED).clicked() {
                                action = Some(DashboardAction::ClearCustomStatus);
                            }
                        }

                        if snapshot.locked && !is_private_active {
                            ui.add_space(theme::SPACE_XS);
                            ui.label(
                                RichText::new("Locked")
                                    .font(theme::semibold_font(11.5))
                                    .color(theme::STATUS_RED),
                            );
                        }
                    });

                    let detail = primary_card_detail(snapshot);
                    ui.add(
                        Label::new(
                            RichText::new(detail)
                                .font(theme::regular_font(13.0))
                                .color(theme::TEXT_SECONDARY),
                        )
                        .truncate(),
                    );

                    if is_private_active {
                        ui.add(
                            Label::new(
                                RichText::new("Active window details hidden.")
                                    .font(theme::regular_font(12.5))
                                    .color(theme::TEXT_MUTED),
                            )
                            .truncate(),
                        );
                    } else if let Some(title) = snapshot
                        .window_title
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        ui.add(
                            Label::new(
                                RichText::new(title)
                                    .font(theme::regular_font(12.5))
                                    .color(theme::TEXT_MUTED),
                            )
                            .truncate(),
                        );
                    }

                    if snapshot.rpc_enabled
                        && let Some(elapsed) =
                            elapsed_secs_from_start(snapshot.session_start_unix, now_unix)
                    {
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.label(
                                RichText::new(format_elapsed_duration(elapsed))
                                    .font(theme::tabular_font(12.5))
                                    .color(theme::ACCENT_BLURPLE),
                            );
                            ui.label(
                                RichText::new(" elapsed")
                                    .font(theme::regular_font(12.0))
                                    .color(theme::TEXT_MUTED),
                            );
                        });
                    }
                });
            });
        }

        if let Some(err) = snapshot
            .last_error
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            ui.add_space(theme::SPACE_MD);
            theme::hairline_divider(ui);
            ui.add_space(theme::SPACE_SM);
            ui.add(
                Label::new(
                    RichText::new(err)
                        .font(theme::regular_font(12.0))
                        .color(theme::STATUS_RED),
                )
                .wrap(),
            );
        }
    });

    ui.add_space(theme::SPACE_LG);

    // Calm action bar: neutral secondary controls, Blurple only when resuming paused RPC,
    // Coral Red only for Unlock. Wraps cleanly below 680px inner width so 700x480 never collides.
    let render_primary_actions = |ui: &mut Ui, action: &mut Option<DashboardAction>| {
        let rpc_clicked = if snapshot.rpc_enabled {
            theme::secondary_button(ui, "Pause RPC").clicked()
        } else {
            theme::primary_button(ui, "Resume RPC").clicked()
        };
        if rpc_clicked {
            *action = Some(DashboardAction::ToggleRpc);
        }

        let can_toggle_lock =
            !snapshot.private_mode && (snapshot.locked || snapshot.current_process.is_some());
        let lock_response = ui
            .add_enabled_ui(can_toggle_lock, |ui| {
                if snapshot.locked {
                    theme::danger_button(ui, "Unlock")
                } else {
                    theme::secondary_button(ui, "Lock app")
                }
            })
            .inner;
        if lock_response.clicked() {
            *action = Some(DashboardAction::ToggleLock);
        }

        let private_label = if snapshot.private_mode {
            "Exit private"
        } else {
            "Private mode"
        };
        if theme::secondary_button(ui, private_label).clicked() {
            *action = Some(DashboardAction::TogglePrivateMode);
        }

        if theme::secondary_button(ui, "Custom status").clicked() {
            *action = Some(DashboardAction::OpenCustomStatus);
        }

        if theme::secondary_button(ui, "Reload config").clicked() {
            *action = Some(DashboardAction::ReloadConfig);
        }
    };

    if ui.available_width() >= 680.0 {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = theme::SPACE_SM;
            render_primary_actions(ui, &mut action);

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::secondary_button(ui, "Hide to tray").clicked() {
                    action = Some(DashboardAction::HideToTray);
                }
            });
        });
    } else {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(theme::SPACE_SM, theme::SPACE_SM);
            render_primary_actions(ui, &mut action);
            if theme::secondary_button(ui, "Hide to tray").clicked() {
                action = Some(DashboardAction::HideToTray);
            }
        });
    }

    ui.add_space(theme::SPACE_MD);

    // Quiet metadata line for current process (never shares a row with long wrapped notes).
    if !is_unconfigured
        && !is_private_active
        && let Some(proc_name) = snapshot
            .current_process
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        let source_label = if snapshot.is_custom_mapping {
            "Custom mapping"
        } else {
            "Default mapping"
        };
        ui.add(
            Label::new(
                RichText::new(format!("Process: {proc_name}  ({source_label})"))
                    .font(theme::regular_font(11.5))
                    .color(theme::TEXT_MUTED),
            )
            .truncate(),
        );
    }

    if let Some((msg, is_error)) = status_note {
        ui.add_space(theme::SPACE_XS);
        let color = if *is_error {
            theme::STATUS_RED
        } else {
            theme::TEXT_MUTED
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

    action
}

fn activity_type_prefix(activity_type: PresenceActivityType) -> Option<&'static str> {
    match activity_type {
        PresenceActivityType::Playing => None,
        PresenceActivityType::Listening => Some("Listening to"),
        PresenceActivityType::Watching => Some("Watching"),
        PresenceActivityType::Competing => Some("Competing in"),
    }
}

fn primary_card_heading(snapshot: &EngineSnapshot) -> &str {
    if !snapshot.rpc_enabled {
        return "Presence paused";
    }
    if snapshot.status == ConnectionStatus::Unconfigured {
        return "Discord Client ID required";
    }
    if snapshot.private_mode {
        return "Private mode";
    }
    snapshot
        .app_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("No active application")
}

fn primary_card_detail(snapshot: &EngineSnapshot) -> &str {
    if !snapshot.rpc_enabled {
        return "Resume RPC to broadcast your active window to Discord.";
    }
    if snapshot.status == ConnectionStatus::Unconfigured {
        return "Open Settings and enter your Discord Application Client ID.";
    }
    if snapshot.private_mode {
        return snapshot
            .detail
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(crate::config::DEFAULT_PRIVATE_STATUS_TEXT);
    }
    snapshot
        .detail
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Waiting for a foreground window.")
}
