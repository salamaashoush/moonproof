mod proof_engine;

use proof_engine::{PlatformConfig, PlatformHints, ProofEngine, ProofRequest, ProofResponse};
use std::sync::Arc;
use tauri::State;

#[derive(Debug, serde::Serialize)]
struct AppError {
    message: String,
}

impl From<anyhow::Error> for AppError {
    fn from(err: anyhow::Error) -> Self {
        Self {
            message: err.to_string(),
        }
    }
}

#[tauri::command]
async fn prove_transaction(
    engine: State<'_, Arc<ProofEngine>>,
    transaction: Vec<u8>,
    network_id: String,
    platform_hints: Option<PlatformHints>,
) -> Result<ProofResponse, AppError> {
    let request = ProofRequest {
        transaction,
        network_id,
        platform_hints: platform_hints.unwrap_or_default(),
    };

    engine.prove_transaction(request).await.map_err(Into::into)
}

#[tauri::command]
async fn prove_incremental(
    engine: State<'_, Arc<ProofEngine>>,
    transaction: Vec<u8>,
    network_id: String,
) -> Result<ProofResponse, AppError> {
    let request = ProofRequest {
        transaction,
        network_id,
        platform_hints: PlatformHints {
            low_memory: true,
            background_mode: false,
            max_parallel: Some(1),
        },
    };

    engine.prove_incremental(request).await.map_err(Into::into)
}

#[tauri::command]
async fn load_proving_key(
    engine: State<'_, Arc<ProofEngine>>,
    key_location: String,
) -> Result<Vec<u8>, AppError> {
    engine
        .load_proving_key(&key_location)
        .await
        .map(|arc| (*arc).clone())
        .map_err(Into::into)
}

#[tauri::command]
fn get_platform_info(engine: State<'_, Arc<ProofEngine>>) -> String {
    engine.get_platform_info()
}

#[tauri::command]
fn get_system_info() -> serde_json::Value {
    serde_json::json!({
        "cpu_cores": num_cpus::get(),
        "cpu_physical": num_cpus::get_physical(),
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
    })
}

fn get_platform_config() -> PlatformConfig {
    #[cfg(mobile)]
    {
        PlatformConfig::Mobile {
            low_memory_mode: true,
            background_proving: false,
        }
    }

    #[cfg(not(mobile))]
    {
        PlatformConfig::Desktop {
            max_threads: num_cpus::get(),
            cache_size_mb: 200,
        }
    }
}

#[tauri::command]
async fn check_proof(
    engine: State<'_, Arc<ProofEngine>>,
    proof_bytes: Vec<u8>,
) -> Result<Vec<Option<u64>>, AppError> {
    engine.check_proof(&proof_bytes).await.map_err(Into::into)
}

#[tauri::command]
async fn prove_raw(
    engine: State<'_, Arc<ProofEngine>>,
    proof_preimage: Vec<u8>,
    binding_input: Option<Vec<u8>>,
) -> Result<Vec<u8>, AppError> {
    let binding = binding_input
        .map(|b| {
            use midnight_transient_crypto::curve::Fr;
            use midnight_serialize::tagged_deserialize;
            let fr: Fr = tagged_deserialize(&mut &b[..]).map_err(|e| AppError {
                message: format!("Failed to deserialize binding input: {}", e),
            })?;
            Ok::<Fr, AppError>(fr)
        })
        .transpose()?;

    engine
        .prove_raw(&proof_preimage, binding)
        .await
        .map_err(Into::into)
}

#[tauri::command]
async fn ensure_params(engine: State<'_, Arc<ProofEngine>>) -> Result<(), AppError> {
    engine.ensure_params_available().await.map_err(Into::into)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let proof_engine = ProofEngine::new(get_platform_config())
        .expect("Failed to initialize proof engine");
    let proof_engine = Arc::new(proof_engine);

    // Optionally preload params in background
    #[cfg(not(mobile))]
    {
        let engine_clone = proof_engine.clone();
        std::thread::spawn(move || {
            let rt = tokio::runtime::Runtime::new().unwrap();
            rt.block_on(async move {
                if let Err(e) = engine_clone.ensure_params_available().await {
                    eprintln!("Failed to preload params: {}", e);
                }
            });
        });
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(proof_engine)
        .invoke_handler(tauri::generate_handler![
            prove_transaction,
            prove_incremental,
            prove_raw,
            check_proof,
            load_proving_key,
            ensure_params,
            get_platform_info,
            get_system_info,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
