// The startup gate: the main window waits behind it until the update check has decided.

use tokio::sync::watch;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Asking the download server whether there is a new launcher.
    Checking,
    /// Downloading and installing one: the update window shows, the main window stays hidden.
    Updating,
    /// The launcher may open.
    Open,
}

pub struct Gate {
    tx: watch::Sender<Phase>,
}

impl Gate {
    pub fn new() -> Self {
        Self { tx: watch::Sender::new(Phase::Checking) }
    }

    pub fn phase(&self) -> Phase {
        *self.tx.borrow()
    }

    pub fn set(&self, phase: Phase) {
        self.tx.send_replace(phase);
    }

    pub async fn wait_open(&self) {
        let mut rx = self.tx.subscribe();
        // The sender lives as long as `self`, so this only ends once the gate is open.
        let _ = rx.wait_for(|phase| *phase == Phase::Open).await;
    }
}

impl Default for Gate {
    fn default() -> Self {
        Self::new()
    }
}

/// Which window a second start of the launcher brings to the front. While the check runs,
/// nothing: the main window shows by itself a moment later.
pub fn second_start_target(phase: Phase) -> Option<&'static str> {
    match phase {
        Phase::Checking => None,
        Phase::Updating => Some("update"),
        Phase::Open => Some("main"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[tokio::test]
    async fn wait_open_returns_once_the_gate_opens() {
        let gate = Arc::new(Gate::new());
        assert_eq!(gate.phase(), Phase::Checking);
        let waiter = {
            let g = gate.clone();
            tokio::spawn(async move { g.wait_open().await })
        };
        tokio::task::yield_now().await;
        assert!(!waiter.is_finished());
        gate.set(Phase::Open);
        waiter.await.unwrap();
    }

    #[test]
    fn second_start_target_follows_the_phase() {
        assert_eq!(second_start_target(Phase::Checking), None);
        assert_eq!(second_start_target(Phase::Updating), Some("update"));
        assert_eq!(second_start_target(Phase::Open), Some("main"));
    }
}
