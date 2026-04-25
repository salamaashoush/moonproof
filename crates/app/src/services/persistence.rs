//! Persistent storage for proof history and app settings using sled.

use anyhow::{Context, Result};

use crate::state::{AppSettings, ProofEntry};

pub struct Storage {
    db: sled::Db,
}

const HISTORY_TREE: &str = "proof_history";
const SETTINGS_KEY: &[u8] = b"app_settings";

impl Storage {
    pub fn open() -> Result<Self> {
        let dir = dirs::data_dir()
            .unwrap_or_else(|| std::path::PathBuf::from("."))
            .join("moonproof");
        std::fs::create_dir_all(&dir).context("Failed to create data directory")?;
        let db = sled::open(dir.join("moonproof.db")).context("Failed to open database")?;
        Ok(Self { db })
    }

    // --- History ---

    pub fn save_proof_entry(&self, entry: &ProofEntry) -> Result<()> {
        let tree = self.db.open_tree(HISTORY_TREE)?;
        let value = serde_json::to_vec(entry)?;
        tree.insert(entry.id.as_bytes(), value)?;
        Ok(())
    }

    pub fn list_proof_entries(&self) -> Result<Vec<ProofEntry>> {
        let tree = self.db.open_tree(HISTORY_TREE)?;
        let mut entries = Vec::new();
        for item in tree.iter() {
            let (_, value) = item?;
            let entry: ProofEntry = serde_json::from_slice(&value)?;
            entries.push(entry);
        }
        // Sort by timestamp descending (newest first)
        entries.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
        Ok(entries)
    }

    pub fn clear_history(&self) -> Result<()> {
        let tree = self.db.open_tree(HISTORY_TREE)?;
        tree.clear()?;
        Ok(())
    }

    // --- Settings ---

    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        let value = serde_json::to_vec(settings)?;
        self.db.insert(SETTINGS_KEY, value)?;
        Ok(())
    }

    pub fn load_settings(&self) -> Result<AppSettings> {
        match self.db.get(SETTINGS_KEY)? {
            Some(value) => Ok(serde_json::from_slice(&value)?),
            None => Ok(AppSettings::default()),
        }
    }
}
