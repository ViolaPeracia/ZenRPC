//! Discord Rich Presence IPC trait and native client wrapper.

use discord_rich_presence::{DiscordIpc, DiscordIpcClient, activity};
use thiserror::Error;

use crate::config::{
    PresenceActivityType, PresenceButton, is_valid_discord_client_id, sanitize_presence_buttons,
};
use crate::engine::truncate_utf8;

/// Maximum UTF-8 byte length accepted by Discord Rich Presence text fields.
pub const DISCORD_MAX_FIELD_BYTES: usize = 128;
/// Minimum character count accepted by Discord Rich Presence text fields.
pub const DISCORD_MIN_FIELD_CHARS: usize = 2;

/// Discord Rich Presence activity fields sent over local IPC.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ActivityPayload {
    pub details: String,
    pub state: Option<String>,
    pub large_image: Option<String>,
    pub large_text: Option<String>,
    pub small_image: Option<String>,
    pub small_text: Option<String>,
    pub activity_type: PresenceActivityType,
    pub buttons: Vec<PresenceButton>,
    pub start_timestamp: i64,
}

/// Typed errors returned by [`RpcClient`] implementations.
#[derive(Debug, Error)]
pub enum RpcError {
    #[error("Discord RPC is not connected")]
    NotConnected,
    #[error(
        "Invalid Discord Client ID. Enter the 17–20 digit Application ID from Discord Developer Portal."
    )]
    InvalidClientId(String),
    #[error("{0}")]
    Ipc(String),
}

/// Converts raw `discord-rich-presence` IPC errors into plain, user-friendly status messages.
pub fn friendly_ipc_error(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("broken pipe")
        || lower.contains("pipe is being closed")
        || lower.contains("pipe has been ended")
        || lower.contains("os error 232")
        || lower.contains("os error 109")
        || lower.contains("unexpected eof")
    {
        return "Lost connection to Discord. Waiting for Discord to reopen.".to_string();
    }
    if lower.contains("failed to connect to ipc socket")
        || lower.contains("no such file")
        || lower.contains("cannot find the file")
        || lower.contains("os error 2")
        || lower.contains("connection refused")
    {
        return "Discord desktop app is not running. Open Discord to connect.".to_string();
    }
    format!("Could not communicate with Discord: {raw}")
}

/// Abstraction over Discord IPC owned exclusively by the presence engine thread.
pub trait RpcClient: Send {
    fn connect(&mut self, client_id: &str) -> Result<(), RpcError>;
    fn set_activity(&mut self, payload: &ActivityPayload) -> Result<(), RpcError>;
    fn clear_activity(&mut self) -> Result<(), RpcError>;
    fn close(&mut self);
    fn is_connected(&self) -> bool;
}

/// Sanitizes a text field for Discord IPC: trims whitespace, truncates safely to
/// `<= max_bytes` on a UTF-8 character boundary, and returns `None` if fewer than 2 chars.
pub fn sanitize_discord_field(raw: &str, max_bytes: usize) -> Option<&str> {
    let trimmed = raw.trim();
    let truncated = truncate_utf8(trimmed, max_bytes).trim();
    if truncated.chars().count() >= DISCORD_MIN_FIELD_CHARS {
        Some(truncated)
    } else {
        None
    }
}

/// Native Discord IPC client backed by `discord-rich-presence`.
#[derive(Debug, Default)]
pub struct DiscordRpcClient {
    inner: Option<DiscordIpcClient>,
    connected: bool,
}

impl DiscordRpcClient {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Drop for DiscordRpcClient {
    fn drop(&mut self) {
        self.close();
    }
}

impl RpcClient for DiscordRpcClient {
    fn connect(&mut self, client_id: &str) -> Result<(), RpcError> {
        let trimmed = client_id.trim();
        if !is_valid_discord_client_id(trimmed) {
            return Err(RpcError::InvalidClientId(trimmed.to_string()));
        }

        // Always close any previous pipe/socket cleanly before reconnecting.
        self.close();

        let mut client = DiscordIpcClient::new(trimmed);
        client
            .connect()
            .map_err(|err| RpcError::Ipc(friendly_ipc_error(&err.to_string())))?;

        self.inner = Some(client);
        self.connected = true;
        Ok(())
    }

    fn set_activity(&mut self, payload: &ActivityPayload) -> Result<(), RpcError> {
        if !self.connected {
            return Err(RpcError::NotConnected);
        }

        let discord_activity_type = match payload.activity_type {
            PresenceActivityType::Playing => activity::ActivityType::Playing,
            PresenceActivityType::Listening => activity::ActivityType::Listening,
            PresenceActivityType::Watching => activity::ActivityType::Watching,
            PresenceActivityType::Competing => activity::ActivityType::Competing,
        };

        let mut act = activity::Activity::new()
            .activity_type(discord_activity_type)
            .timestamps(activity::Timestamps::new().start(payload.start_timestamp));

        if let Some(details) = sanitize_discord_field(&payload.details, DISCORD_MAX_FIELD_BYTES) {
            act = act.details(details);
        }

        if let Some(state) = payload
            .state
            .as_deref()
            .and_then(|s| sanitize_discord_field(s, DISCORD_MAX_FIELD_BYTES))
        {
            act = act.state(state);
        }

        let large_image = payload
            .large_image
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let large_text = payload
            .large_text
            .as_deref()
            .and_then(|s| sanitize_discord_field(s, DISCORD_MAX_FIELD_BYTES));
        let small_image = payload
            .small_image
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let small_text = payload
            .small_text
            .as_deref()
            .and_then(|s| sanitize_discord_field(s, DISCORD_MAX_FIELD_BYTES));

        if large_image.is_some()
            || large_text.is_some()
            || small_image.is_some()
            || small_text.is_some()
        {
            let mut assets = activity::Assets::new();
            if let Some(img) = large_image {
                assets = assets.large_image(img);
            }
            if let Some(text) = large_text {
                assets = assets.large_text(text);
            }
            if let Some(img) = small_image {
                assets = assets.small_image(img);
            }
            if let Some(text) = small_text {
                assets = assets.small_text(text);
            }
            act = act.assets(assets);
        }

        let sanitized_buttons = sanitize_presence_buttons(&payload.buttons);
        if !sanitized_buttons.is_empty() {
            let buttons: Vec<activity::Button<'_>> = sanitized_buttons
                .iter()
                .map(|b| activity::Button::new(&b.label, &b.url))
                .collect();
            act = act.buttons(buttons);
        }

        let result = match self.inner.as_mut() {
            Some(client) => client
                .set_activity(act)
                .map_err(|err| RpcError::Ipc(friendly_ipc_error(&err.to_string()))),
            None => Err(RpcError::NotConnected),
        };

        if result.is_err() {
            self.close();
        }
        result
    }

    fn clear_activity(&mut self) -> Result<(), RpcError> {
        if !self.connected {
            return Ok(());
        }

        let result = match self.inner.as_mut() {
            Some(client) => client
                .clear_activity()
                .map_err(|err| RpcError::Ipc(friendly_ipc_error(&err.to_string()))),
            None => Ok(()),
        };

        if result.is_err() {
            self.close();
        }
        result
    }

    fn close(&mut self) {
        self.connected = false;
        if let Some(mut client) = self.inner.take() {
            let _ = client.close();
        }
    }

    fn is_connected(&self) -> bool {
        self.connected
    }
}
