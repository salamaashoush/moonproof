use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackendMode {
    Local,
    Remote,
}

impl std::fmt::Display for BackendMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Local => write!(f, "Local"),
            Self::Remote => write!(f, "Remote"),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppSettings {
    pub backend_mode: BackendMode,
    pub server_port: u16,
    pub remote_url: String,
    pub srs_dir: String,
    pub auto_approve: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            backend_mode: BackendMode::Local,
            server_port: 6300,
            remote_url: "http://localhost:6300".to_string(),
            srs_dir: default_srs_dir(),
            auto_approve: false,
        }
    }
}

fn default_srs_dir() -> String {
    dirs::data_dir()
        .map(|d| d.join("moonproof").join("srs"))
        .unwrap_or_else(|| std::path::PathBuf::from("./srs"))
        .to_string_lossy()
        .to_string()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerStatus {
    Starting,
    Running { port: u16 },
    Error(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProofEntry {
    pub id: String,
    pub timestamp: String,
    pub circuit_name: String,
    pub circuit_k: Option<u8>,
    pub duration_ms: u64,
    pub proof_size: usize,
    pub status: String,
    pub proof_hex: String,
}
