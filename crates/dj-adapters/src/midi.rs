use dj_core::control::{ControlBackend, ControlCommand};
use dj_core::Result;

/// Placeholder MIDI control adapter.
///
/// Wire up `midir` here to map [`ControlCommand`] variants to MIDI CC/Note messages
/// for controllers or DJ software (Mixxx, Traktor, Rekordbox, Serato, Ableton).
#[derive(Debug, Clone)]
pub struct MidiAdapter {
    pub port_name: String,
    sent_count: usize,
}

impl MidiAdapter {
    pub fn new(port_name: impl Into<String>) -> Self {
        Self {
            port_name: port_name.into(),
            sent_count: 0,
        }
    }

    pub fn sent_count(&self) -> usize {
        self.sent_count
    }
}

impl ControlBackend for MidiAdapter {
    fn execute(&mut self, command: ControlCommand) -> Result<()> {
        // TODO: Encode `command` into MIDI CC/Note frames via `midir::MidiOutputConnection`.
        let _ = command;
        self.sent_count += 1;
        Ok(())
    }
}
