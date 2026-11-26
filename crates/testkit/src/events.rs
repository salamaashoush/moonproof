//! Events a call emitted.

use moonproof_ledger::onchain_runtime::state::StateValue;
use moonproof_ledger::Db;

/// One `emit` of a contract's circuit: its declared tag and version, and
/// the value it logged as its atoms' bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// The address of the contract that emitted it.
    pub contract: [u8; 32],
    pub version: u32,
    pub tag: u32,
    pub data: Vec<Vec<u8>>,
}

impl Event {
    pub(crate) fn from_runtime(event: &moonproof_runtime::ir::interp::EmittedEvent) -> Self {
        let data = match &event.value {
            StateValue::<Db>::Cell(value) => {
                value.value.0.iter().map(|atom| atom.0.clone()).collect()
            }
            _ => Vec::new(),
        };
        Self {
            contract: event.contract_address.0 .0,
            version: event.version,
            tag: event.tag,
            data,
        }
    }

    /// The name Compact's standard library gives the event's tag, for the
    /// tags it fixes.
    #[must_use]
    pub fn kind(&self) -> Option<&'static str> {
        Some(match self.tag {
            0 => "ShieldedSpend",
            1 => "ShieldedReceive",
            2 => "ShieldedMint",
            3 => "ShieldedBurn",
            4 => "UnshieldedSpend",
            5 => "UnshieldedReceive",
            6 => "UnshieldedMint",
            7 => "UnshieldedBurn",
            8 => "Paused",
            9 => "Unpaused",
            10 => "Misc",
            _ => return None,
        })
    }
}
