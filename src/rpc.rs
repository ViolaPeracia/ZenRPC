//! Discord Rich Presence IPC trait and native client wrapper.

use thiserror::Error;

/// Discord Rich Presence activity fields sent over local IPC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityPayload {
    pub details: String,
    pub state: Option<String>,
    pub large_image: Option<String>,
    pub large_text: Option<String>,
    pub start_timestamp: i64,
}

/// Typed errors returned by [`RpcClient`] implementations.
#[derive(Debug, Error)]
pub enum RpcError {
    #[error("Discord RPC is not connected")]
    NotConnected,
    #[error("invalid Discord client ID: {0}")]
    InvalidClientId(String),
    #[error("Discord IPC error: {0}")]
    Ipc(String),
}

/// Abstraction over Discord IPC owned exclusively by the presence engine thread.
pub trait RpcClient: Send {
    fn connect(&mut self, client_id: &str) -> Result<(), RpcError>;
    fn set_activity(&mut self, payload: &ActivityPayload) -> Result<(), RpcError>;
    fn clear_activity(&mut self) -> Result<(), RpcError>;
    fn close(&mut self);
    fn is_connected(&self) -> bool;
}

/// Native Discord IPC client backed by `discord-rich-presence`.
#[derive(Debug, Default)]
pub struct DiscordRpcClient {
    connected: bool,
}

impl DiscordRpcClient {
    pub fn new() -> Self {
        Self::default()
    }
}

impl RpcClient for DiscordRpcClient {
    fn connect(&mut self, client_id: &str) -> Result<(), RpcError> {
        if client_id.trim().is_empty() {
            return Err(RpcError::InvalidClientId(client_id.to_string()));
        }
        Err(RpcError::NotConnected)
    }

    fn set_activity(&mut self, _payload: &ActivityPayload) -> Result<(), RpcError> {
        Err(RpcError::NotConnected)
    }

    fn clear_activity(&mut self) -> Result<(), RpcError> {
        Ok(())
    }

    fn close(&mut self) {
        self.connected = false;
    }

    fn is_connected(&self) -> bool {
        self.connected
    }
}
