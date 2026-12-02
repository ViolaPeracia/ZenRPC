//! Cross-platform system tray controller with Blurple/Red status icon and channel menu actions.

use std::path::PathBuf;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::engine::{ConnectionStatus, EngineCommand, EngineHandle, EngineSnapshot};

const ICON_SIZE: u32 = 64;
const ACTIVE_BLURPLE: [u8; 3] = [88, 101, 242];
const LOCKED_RED: [u8; 3] = [218, 55, 60];
const CENTER_WHITE: [u8; 3] = [255, 255, 255];

/// Commands sent from the system tray or single-instance wake listener to the GUI event loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiCommand {
    ShowWindow,
    Quit,
}

/// Generates a 64x64 RGBA circular tray icon with a crisp white center dot.
///
/// Uses Discord Blurple (`#5865F2`) when active and Coral Red (`#DA373C`) when locked.
pub fn generate_tray_icon_rgba(locked: bool) -> (Vec<u8>, u32, u32) {
    let base = if locked { LOCKED_RED } else { ACTIVE_BLURPLE };
    let mut rgba = vec![0u8; (ICON_SIZE * ICON_SIZE * 4) as usize];

    let center = (ICON_SIZE as f32 - 1.0) * 0.5;
    let outer_radius = 28.0_f32;
    let inner_radius = 9.0_f32;

    for y in 0..ICON_SIZE {
        for x in 0..ICON_SIZE {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            let idx = ((y * ICON_SIZE + x) * 4) as usize;

            if dist <= inner_radius - 0.5 {
                rgba[idx..idx + 4].copy_from_slice(&[
                    CENTER_WHITE[0],
                    CENTER_WHITE[1],
                    CENTER_WHITE[2],
                    255,
                ]);
            } else if dist < inner_radius + 0.5 {
                let t = dist - (inner_radius - 0.5);
                let r = lerp_u8(CENTER_WHITE[0], base[0], t);
                let g = lerp_u8(CENTER_WHITE[1], base[1], t);
                let b = lerp_u8(CENTER_WHITE[2], base[2], t);
                rgba[idx..idx + 4].copy_from_slice(&[r, g, b, 255]);
            } else if dist <= outer_radius - 0.5 {
                rgba[idx..idx + 4].copy_from_slice(&[base[0], base[1], base[2], 255]);
            } else if dist < outer_radius + 0.5 {
                let alpha = ((outer_radius + 0.5 - dist).clamp(0.0, 1.0) * 255.0).round() as u8;
                rgba[idx..idx + 4].copy_from_slice(&[base[0], base[1], base[2], alpha]);
            }
        }
    }

    (rgba, ICON_SIZE, ICON_SIZE)
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    let clamped = t.clamp(0.0, 1.0);
    (f32::from(a) * (1.0 - clamped) + f32::from(b) * clamped).round() as u8
}

fn build_tray_icon(locked: bool) -> Result<Icon, String> {
    let (rgba, width, height) = generate_tray_icon_rgba(locked);
    Icon::from_rgba(rgba, width, height).map_err(|err| format!("Failed to build tray icon: {err}"))
}

/// Computes the tray hover tooltip string from the latest engine snapshot.
pub fn tray_tooltip_for_snapshot(snapshot: &EngineSnapshot) -> String {
    if !snapshot.rpc_enabled || snapshot.status == ConnectionStatus::Paused {
        "ZenRPC (Paused)".to_string()
    } else if snapshot.private_mode {
        "ZenRPC [Private]".to_string()
    } else if snapshot.manual_mode {
        "ZenRPC [Custom]".to_string()
    } else if snapshot.locked {
        "ZenRPC [Locked]".to_string()
    } else {
        "ZenRPC".to_string()
    }
}

/// Computes the Pause/Resume RPC menu label from the latest engine snapshot.
pub fn rpc_toggle_label(snapshot: &EngineSnapshot) -> &'static str {
    if snapshot.rpc_enabled {
        "Pause RPC"
    } else {
        "Resume RPC"
    }
}

/// Computes the Enable/Disable Private Mode menu label from the latest engine snapshot.
pub fn private_toggle_label(snapshot: &EngineSnapshot) -> &'static str {
    if snapshot.private_mode {
        "Disable Private Mode"
    } else {
        "Enable Private Mode"
    }
}

/// Computes the Lock/Unlock menu label from the latest engine snapshot.
pub fn lock_toggle_label(snapshot: &EngineSnapshot) -> String {
    if snapshot.locked {
        if snapshot.private_mode {
            return "Unlock".to_string();
        }
        if let Some(app_name) = snapshot.app_name.as_deref().filter(|s| !s.is_empty()) {
            format!("Unlock ({app_name})")
        } else if let Some(proc_name) = snapshot
            .current_process
            .as_deref()
            .filter(|s| !s.is_empty())
        {
            format!("Unlock ({proc_name})")
        } else {
            "Unlock".to_string()
        }
    } else {
        "Lock app".to_string()
    }
}

/// Native system tray controller forwarding all menu/click actions over channels.
pub struct SystemTrayController {
    tray_icon: TrayIcon,
    include_show_dashboard: bool,
    show_item_id: Option<MenuId>,
    toggle_rpc_item: MenuItem,
    toggle_lock_item: MenuItem,
    toggle_private_item: MenuItem,
    clear_custom_item: MenuItem,
    reload_item_id: MenuId,
    open_config_item_id: MenuId,
    quit_item_id: MenuId,
    engine: EngineHandle,
    ui_tx: Sender<UiCommand>,
    config_path: PathBuf,
    last_locked: bool,
    last_tooltip: String,
    last_rpc_label: String,
    last_lock_label: String,
    last_lock_enabled: bool,
    last_private_label: String,
    last_manual_mode: bool,
}

impl SystemTrayController {
    /// Creates the native system tray icon and context menu.
    pub fn new(
        include_show_dashboard: bool,
        engine: EngineHandle,
        ui_tx: Sender<UiCommand>,
        config_path: PathBuf,
    ) -> Result<Self, String> {
        let initial = engine.snapshot();
        let initial_tooltip = tray_tooltip_for_snapshot(&initial);
        let initial_rpc_label = rpc_toggle_label(&initial).to_string();
        let initial_lock_label = lock_toggle_label(&initial);
        let initial_lock_enabled = !initial.private_mode;
        let initial_private_label = private_toggle_label(&initial).to_string();
        let initial_manual_mode = initial.manual_mode;

        let menu = Menu::new();

        let show_item_id = if include_show_dashboard {
            let show_item = MenuItem::new("Show Dashboard", true, None);
            let id = show_item.id().clone();
            menu.append(&show_item)
                .map_err(|err| format!("Failed to add Show Dashboard item: {err}"))?;
            menu.append(&PredefinedMenuItem::separator())
                .map_err(|err| format!("Failed to add menu separator: {err}"))?;
            Some(id)
        } else {
            None
        };

        let toggle_rpc_item = MenuItem::new(&initial_rpc_label, true, None);
        let toggle_lock_item = MenuItem::new(&initial_lock_label, initial_lock_enabled, None);
        let toggle_private_item = MenuItem::new(&initial_private_label, true, None);
        let clear_custom_item = MenuItem::new("Clear Custom Status", initial_manual_mode, None);
        let reload_item = MenuItem::new("Reload config", true, None);
        let open_config_item = MenuItem::new("Open config.json", true, None);
        let quit_item = MenuItem::new("Quit", true, None);

        let reload_item_id = reload_item.id().clone();
        let open_config_item_id = open_config_item.id().clone();
        let quit_item_id = quit_item.id().clone();

        menu.append(&toggle_rpc_item)
            .map_err(|err| format!("Failed to add RPC toggle item: {err}"))?;
        menu.append(&toggle_lock_item)
            .map_err(|err| format!("Failed to add Lock toggle item: {err}"))?;
        menu.append(&toggle_private_item)
            .map_err(|err| format!("Failed to add Private Mode toggle item: {err}"))?;
        menu.append(&clear_custom_item)
            .map_err(|err| format!("Failed to add Clear Custom Status item: {err}"))?;
        menu.append(&PredefinedMenuItem::separator())
            .map_err(|err| format!("Failed to add menu separator: {err}"))?;
        menu.append(&reload_item)
            .map_err(|err| format!("Failed to add Reload config item: {err}"))?;
        menu.append(&open_config_item)
            .map_err(|err| format!("Failed to add Open config item: {err}"))?;
        menu.append(&PredefinedMenuItem::separator())
            .map_err(|err| format!("Failed to add menu separator: {err}"))?;
        menu.append(&quit_item)
            .map_err(|err| format!("Failed to add Quit item: {err}"))?;

        let icon = build_tray_icon(initial.locked)?;
        let tray_icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip(&initial_tooltip)
            .with_icon(icon)
            .with_menu_on_left_click(!include_show_dashboard)
            .build()
            .map_err(|err| format!("Failed to create system tray icon: {err}"))?;

        Ok(Self {
            tray_icon,
            include_show_dashboard,
            show_item_id,
            toggle_rpc_item,
            toggle_lock_item,
            toggle_private_item,
            clear_custom_item,
            reload_item_id,
            open_config_item_id,
            quit_item_id,
            engine,
            ui_tx,
            config_path,
            last_locked: initial.locked,
            last_tooltip: initial_tooltip,
            last_rpc_label: initial_rpc_label,
            last_lock_label: initial_lock_label,
            last_lock_enabled: initial_lock_enabled,
            last_private_label: initial_private_label,
            last_manual_mode: initial_manual_mode,
        })
    }

    /// Synchronizes tray icon color, tooltip, and menu item labels when snapshot state changes.
    pub fn sync_from_snapshot(&mut self, snapshot: &EngineSnapshot) {
        if snapshot.locked != self.last_locked {
            match build_tray_icon(snapshot.locked) {
                Ok(icon) => {
                    if let Err(err) = self.tray_icon.set_icon(Some(icon)) {
                        tracing::warn!(%err, "failed to update tray icon");
                    } else {
                        self.last_locked = snapshot.locked;
                    }
                }
                Err(err) => tracing::warn!(%err, "failed to generate tray icon"),
            }
        }

        let tooltip = tray_tooltip_for_snapshot(snapshot);
        if tooltip != self.last_tooltip {
            if let Err(err) = self.tray_icon.set_tooltip(Some(&tooltip)) {
                tracing::warn!(%err, "failed to update tray tooltip");
            } else {
                self.last_tooltip = tooltip;
            }
        }

        let rpc_label = rpc_toggle_label(snapshot);
        if rpc_label != self.last_rpc_label {
            self.toggle_rpc_item.set_text(rpc_label);
            self.last_rpc_label.clear();
            self.last_rpc_label.push_str(rpc_label);
        }

        let lock_label = lock_toggle_label(snapshot);
        if lock_label != self.last_lock_label {
            self.toggle_lock_item.set_text(&lock_label);
            self.last_lock_label = lock_label;
        }

        let lock_enabled = !snapshot.private_mode;
        if lock_enabled != self.last_lock_enabled {
            self.toggle_lock_item.set_enabled(lock_enabled);
            self.last_lock_enabled = lock_enabled;
        }

        let private_label = private_toggle_label(snapshot);
        if private_label != self.last_private_label {
            self.toggle_private_item.set_text(private_label);
            self.last_private_label.clear();
            self.last_private_label.push_str(private_label);
        }

        if snapshot.manual_mode != self.last_manual_mode {
            self.clear_custom_item.set_enabled(snapshot.manual_mode);
            self.last_manual_mode = snapshot.manual_mode;
        }
    }

    /// Drains pending tray menu and click events, routing actions strictly over channels.
    ///
    /// Returns `true` when the user selected `Quit`.
    pub fn poll_events(&self) -> bool {
        let mut quit_requested = false;

        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if self.show_item_id.as_ref() == Some(&event.id) {
                let _ = self.ui_tx.send(UiCommand::ShowWindow);
            } else if event.id == *self.toggle_rpc_item.id() {
                let _ = self.engine.send(EngineCommand::ToggleRpc);
            } else if event.id == *self.toggle_lock_item.id() {
                let _ = self.engine.send(EngineCommand::ToggleLock);
            } else if event.id == *self.toggle_private_item.id() {
                let _ = self.engine.send(EngineCommand::TogglePrivateMode);
            } else if event.id == *self.clear_custom_item.id() {
                let _ = self.engine.send(EngineCommand::SetManualStatus(None));
            } else if event.id == self.reload_item_id {
                let _ = self.engine.send(EngineCommand::ReloadConfig);
            } else if event.id == self.open_config_item_id {
                if let Err(err) = crate::platform::open_path_externally(&self.config_path) {
                    tracing::warn!(%err, "failed to open config.json from system tray");
                }
            } else if event.id == self.quit_item_id {
                let _ = self.engine.send(EngineCommand::Shutdown);
                let _ = self.ui_tx.send(UiCommand::Quit);
                quit_requested = true;
            }
        }

        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            if self.include_show_dashboard {
                let should_show = matches!(
                    event,
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } | TrayIconEvent::DoubleClick {
                        button: MouseButton::Left,
                        ..
                    }
                );
                if should_show {
                    let _ = self.ui_tx.send(UiCommand::ShowWindow);
                }
            }
        }

        quit_requested
    }
}

/// Runs the pure `--tray` event loop (without initializing `eframe`/GPU) until Quit or Ctrl+C.
pub fn run_tray_only_loop(
    engine: EngineHandle,
    config_path: PathBuf,
    ui_tx: Sender<UiCommand>,
    ui_rx: Receiver<UiCommand>,
) -> Result<(), String> {
    let mut controller = SystemTrayController::new(false, engine.clone(), ui_tx, config_path)?;

    loop {
        if pump_platform_messages() {
            break;
        }

        if controller.poll_events() {
            break;
        }

        let mut received_quit = false;
        while let Ok(cmd) = ui_rx.try_recv() {
            if cmd == UiCommand::Quit {
                received_quit = true;
            }
        }
        if received_quit {
            break;
        }

        let snapshot = engine.snapshot();
        controller.sync_from_snapshot(&snapshot);

        std::thread::sleep(Duration::from_millis(50));
    }

    let _ = engine.send(EngineCommand::Shutdown);
    Ok(())
}

/// Pumps pending Win32 messages for the tray window; returns `true` on `WM_QUIT`.
#[cfg(windows)]
fn pump_platform_messages() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage, WM_QUIT,
    };

    let mut msg = MSG::default();
    loop {
        // SAFETY: `&mut msg` is a valid, aligned writable `MSG` struct. Passing `None`
        // for `hwnd` retrieves messages for any window on the current thread (the tray).
        let has_msg = unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool();
        if !has_msg {
            return false;
        }
        if msg.message == WM_QUIT {
            return true;
        }
        // SAFETY: `msg` was just populated by `PeekMessageW`.
        let _ = unsafe { TranslateMessage(&msg) };
        let _ = unsafe { DispatchMessageW(&msg) };
    }
}

#[cfg(not(windows))]
fn pump_platform_messages() -> bool {
    false
}
