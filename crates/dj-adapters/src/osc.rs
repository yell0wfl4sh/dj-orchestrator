use dj_core::control::{ControlBackend, ControlCommand};
use dj_core::Result;

/// Placeholder OSC (Open Sound Control) adapter.
///
/// Wire up `rosc` + UDP sockets here to send OSC messages to Mixxx, Ableton Live,
/// TouchOSC, Resolume, or lighting/visual engines.
#[derive(Debug, Clone)]
pub struct OscAdapter {
    pub target_addr: String,
    sent_count: usize,
}

impl OscAdapter {
    pub fn new(target_addr: impl Into<String>) -> Self {
        Self {
            target_addr: target_addr.into(),
            sent_count: 0,
        }
    }

    pub fn sent_count(&self) -> usize {
        self.sent_count
    }
}

impl ControlBackend for OscAdapter {
    fn execute(&mut self, command: ControlCommand) -> Result<()> {
        // TODO: Serialize `command` as an OSC packet and dispatch over UDP.
        let _ = command;
        self.sent_count += 1;
        Ok(())
    }
}
