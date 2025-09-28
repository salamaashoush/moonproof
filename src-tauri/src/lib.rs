mod proof_engine;
mod http_server;
mod transaction_review;

use proof_engine::{PlatformConfig, PlatformHints, ProofEngine, ProofRequest, ProofResponse};
use std::sync::Arc;
use tauri::{Manager, State};
#[cfg(desktop)]
use tauri::{
    menu::{Menu, MenuItem},
    tray::{TrayIconBuilder, TrayIconEvent},
};
use tokio::sync::RwLock;
use transaction_review::TransactionReviewer;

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

    // System tray will be configured in setup closure for Tauri v2

    let proof_engine_for_setup = proof_engine.clone();

    tauri::Builder::default()
        .plugin(
            tauri_plugin_sql::Builder::default()
                .add_migrations(
                    "sqlite:midnight-prover.db",
                    vec![
                        tauri_plugin_sql::Migration {
                            version: 1,
                            description: "create_networks_table",
                            sql: include_str!("../migrations/001_create_networks_table.sql"),
                            kind: tauri_plugin_sql::MigrationKind::Up,
                        },
                        tauri_plugin_sql::Migration {
                            version: 2,
                            description: "insert_default_networks",
                            sql: include_str!("../migrations/002_insert_default_networks.sql"),
                            kind: tauri_plugin_sql::MigrationKind::Up,
                        },
                        tauri_plugin_sql::Migration {
                            version: 3,
                            description: "add_network_features",
                            sql: include_str!("../migrations/003_add_network_features.sql"),
                            kind: tauri_plugin_sql::MigrationKind::Up,
                        },
                        tauri_plugin_sql::Migration {
                            version: 4,
                            description: "create_transactions_table",
                            sql: include_str!("../migrations/004_create_transactions_table.sql"),
                            kind: tauri_plugin_sql::MigrationKind::Up,
                        },
                    ],
                )
                .build(),
        )
        .plugin(tauri_plugin_opener::init())
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                // Instead of closing, hide the window
                window.hide().unwrap();
                api.prevent_close();
            }
        })
        .setup(move |app| {
            let app_handle = app.handle();
            let transaction_reviewer = Arc::new(RwLock::new(TransactionReviewer::new(app_handle.clone())));
            app.manage(transaction_reviewer.clone());

            // Configure system tray for Tauri v2
            #[cfg(desktop)]
            {
                let menu = Menu::new(app.handle())?;
                let quit = MenuItem::with_id(app.handle(), "quit", "Quit", true, None::<&str>)?;
                let hide = MenuItem::with_id(app.handle(), "hide", "Hide", true, None::<&str>)?;
                let show = MenuItem::with_id(app.handle(), "show", "Show", true, None::<&str>)?;
                menu.append(&show)?;
                menu.append(&hide)?;
                menu.append(&quit)?;

                // Load tray icon using the default icon included by Tauri
                // The TrayIconBuilder will use the default app icon if no icon is specified
                let _tray = TrayIconBuilder::with_id("main")
                    .title("Midnight Prover")
                    .tooltip("Midnight Prover")
                    .menu(&menu)
                    .on_menu_event(move |app, event| {
                        match event.id.as_ref() {
                            "quit" => {
                                std::process::exit(0);
                            }
                            "hide" => {
                                if let Some(window) = app.get_webview_window("main") {
                                    window.hide().unwrap();
                                }
                            }
                            "show" => {
                                if let Some(window) = app.get_webview_window("main") {
                                    window.show().unwrap();
                                    window.set_focus().unwrap();
                                }
                            }
                            _ => {}
                        }
                    })
                    .on_tray_icon_event(|tray, event| {
                        if let TrayIconEvent::Click { .. } = event {
                            let app = tray.app_handle();
                            if let Some(window) = app.get_webview_window("main") {
                                window.show().unwrap();
                                window.set_focus().unwrap();
                            }
                        }
                    })
                    .build(app)?;
            }

            // Start HTTP server in background thread with its own runtime
            let engine_for_server = proof_engine_for_setup.clone();
            let reviewer_for_server = transaction_reviewer.clone();

            std::thread::spawn(move || {
                let rt = tokio::runtime::Runtime::new().unwrap();
                rt.block_on(async move {
                    let port = 6300; // Same default port as proof-server
                    if let Err(e) = http_server::start_server(
                        engine_for_server,
                        reviewer_for_server,
                        port
                    ).await {
                        eprintln!("Failed to start HTTP server: {}", e);
                    }
                });
            });

            Ok(())
        })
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
            transaction_review::approve_transaction,
            transaction_review::reject_transaction,
            transaction_review::get_transaction_details,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
