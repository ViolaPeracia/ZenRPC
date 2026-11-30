//! Activity tab: live Discord Presence Card and calm single-row action bar.

use egui::{Align, Label, Layout, RichText, Ui};

use crate::engine::{ConnectionStatus, EngineSnapshot};
use crate::gui::icons::IconStore;
use crate::gui::theme;
use crate::platform;

/// Official Discord Developer Portal URL for creating/obtaining an Application Client ID.
pub const DISCORD_DEVELOPER_PORTAL_URL: &str = "https://discord.com/developers/applications";

/// User actions triggered from the Activity tab action bar or setup card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DashboardAction {
    ToggleRpc,
    ToggleLock,
    TogglePrivateMode,
    ReloadConfig,
    HideToTray,
    OpenSettings,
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
                        ui.add(
                            Label::new(
                                RichText::new(heading)
                                    .font(theme::semibold_font(15.0))
                                    .color(theme::TEXT_PRIMARY),
                            )
                            .truncate(),
                        );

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

    // Calm single-row action bar: neutral secondary controls, Blurple only when resuming paused RPC,
    // Coral Red only for Unlock.
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = theme::SPACE_SM;

        let rpc_clicked = if snapshot.rpc_enabled {
            theme::secondary_button(ui, "Pause RPC").clicked()
        } else {
            theme::primary_button(ui, "Resume RPC").clicked()
        };
        if rpc_clicked {
            action = Some(DashboardAction::ToggleRpc);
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
            action = Some(DashboardAction::ToggleLock);
        }

        let private_label = if snapshot.private_mode {
            "Exit private"
        } else {
            "Private mode"
        };
        if theme::secondary_button(ui, private_label).clicked() {
            action = Some(DashboardAction::TogglePrivateMode);
        }

        if theme::secondary_button(ui, "Reload config").clicked() {
            action = Some(DashboardAction::ReloadConfig);
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::secondary_button(ui, "Hide to tray").clicked() {
                action = Some(DashboardAction::HideToTray);
            }
        });
    });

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
