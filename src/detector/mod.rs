//! Platform-abstracted active foreground window detection.

/// Information describing the currently focused desktop window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveWindow {
    pub pid: u32,
    pub process_name: String,
    pub title: String,
}

/// Platform detector interface owned by the presence engine actor.
pub trait WindowDetector: Send {
    /// Returns the currently focused window, or `None` when idle or unavailable.
    fn active_window(&mut self) -> Option<ActiveWindow>;
}

struct NoopDetector;

impl WindowDetector for NoopDetector {
    fn active_window(&mut self) -> Option<ActiveWindow> {
        None
    }
}

/// Constructs the default platform-native window detector.
pub fn default_detector() -> Box<dyn WindowDetector> {
    Box::new(NoopDetector)
}
