use dj_core::control::{ControlBackend, ControlCommand};
use dj_core::Result;

/// Dry-run adapter that prints every emitted [`ControlCommand`] to stdout.
#[derive(Debug, Default)]
pub struct StdoutAdapter {
    command_count: usize,
}

impl StdoutAdapter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn command_count(&self) -> usize {
        self.command_count
    }
}

impl ControlBackend for StdoutAdapter {
    fn execute(&mut self, command: ControlCommand) -> Result<()> {
        self.command_count += 1;
        println!("  [CMD {:02}] {command:?}", self.command_count);
        Ok(())
    }
}
