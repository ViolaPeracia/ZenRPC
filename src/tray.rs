//! Cross-platform system tray controller with Blurple/Red status icon and channel menu actions.

/// Commands sent from the system tray or single-instance wake listener to the GUI event loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiCommand {
    ShowWindow,
    Quit,
}
