use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tauri::{AppHandle, Manager, WebviewWindow, Emitter};
use tokio::sync::{oneshot, Mutex};
use tracing::info;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransactionReviewData {
    pub proof_type: String,
    pub data: Vec<u8>,
    pub endpoint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransactionDetails {
    pub proof_type: String,
    pub endpoint: String,
    pub data_size: usize,
    pub timestamp: time::OffsetDateTime,
    pub network_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ReviewResponse {
    Approved,
    Rejected,
}

pub struct TransactionReviewer {
    app_handle: AppHandle,
    pending_review: Arc<Mutex<Option<PendingReview>>>,
}

struct PendingReview {
    data: TransactionReviewData,
    response_sender: oneshot::Sender<ReviewResponse>,
}

impl TransactionReviewer {
    pub fn new(app_handle: AppHandle) -> Self {
        Self {
            app_handle,
            pending_review: Arc::new(Mutex::new(None)),
        }
    }

    pub async fn review_transaction(&self, data: TransactionReviewData) -> Result<()> {
        info!("Requesting transaction review for {}", data.endpoint);

        // Create channels for response
        let (tx, rx) = oneshot::channel();

        // Store pending review
        {
            let mut pending = self.pending_review.lock().await;
            *pending = Some(PendingReview {
                data: data.clone(),
                response_sender: tx,
            });
        }

        // Get the main window (not creating a new one)
        let window = self.app_handle.get_webview_window("main")
            .ok_or_else(|| anyhow!("Main window not found"))?;

        // Prepare transaction details
        let details = TransactionDetails {
            proof_type: data.proof_type,
            endpoint: data.endpoint,
            data_size: data.data.len(),
            timestamp: time::OffsetDateTime::now_utc(),
            network_id: None,
        };

        // Emit the transaction review event to trigger React routing
        window.emit("transaction-review", details)?;

        // Navigate to the transaction review route in React
        window.eval("window.location.pathname = '/review'")?;

        // Show and focus the window
        window.show()?;
        window.set_focus()?;

        // Wait for user response
        match rx.await {
            Ok(ReviewResponse::Approved) => {
                info!("Transaction approved by user");
                Ok(())
            }
            Ok(ReviewResponse::Rejected) => {
                Err(anyhow!("Transaction rejected by user"))
            }
            Err(_) => {
                Err(anyhow!("Review window closed without response"))
            }
        }
    }

    fn create_review_window(&self, _data: &TransactionReviewData) -> Result<WebviewWindow> {
        // DEPRECATED: We now use the main window with React routing
        // Keeping for backward compatibility but not used
        if let Some(window) = self.app_handle.get_webview_window("main") {
            return Ok(window);
        }

        // Create new review window - navigate to /review route
        let window = tauri::webview::WebviewWindowBuilder::new(
            &self.app_handle,
            "transaction-review",
            tauri::WebviewUrl::App("/review".into()),
        )
        .title("Transaction Review")
        .inner_size(700.0, 600.0)
        .resizable(true)
        .closable(true)
        .center()
        .decorations(true)
        .always_on_top(true)
        .build()?;

        Ok(window)
    }

    pub async fn handle_user_response(&self, response: ReviewResponse) -> Result<()> {
        let mut pending = self.pending_review.lock().await;
        if let Some(review) = pending.take() {
            review.response_sender.send(response).map_err(|_| {
                anyhow!("Failed to send review response")
            })?;
        }

        // Hide the review window
        if let Some(window) = self.app_handle.get_webview_window("transaction-review") {
            window.hide()?;
        }

        Ok(())
    }
}

#[tauri::command]
pub async fn approve_transaction(
    reviewer: tauri::State<'_, Arc<tokio::sync::RwLock<TransactionReviewer>>>,
) -> Result<(), String> {
    reviewer.read().await
        .handle_user_response(ReviewResponse::Approved)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn reject_transaction(
    reviewer: tauri::State<'_, Arc<tokio::sync::RwLock<TransactionReviewer>>>,
) -> Result<(), String> {
    reviewer.read().await
        .handle_user_response(ReviewResponse::Rejected)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_transaction_details(
    reviewer: tauri::State<'_, Arc<tokio::sync::RwLock<TransactionReviewer>>>,
) -> Result<Option<TransactionDetails>, String> {
    let reviewer = reviewer.read().await;
    let pending = reviewer.pending_review.lock().await;

    if let Some(ref review) = *pending {
        Ok(Some(TransactionDetails {
            proof_type: review.data.proof_type.clone(),
            endpoint: review.data.endpoint.clone(),
            data_size: review.data.data.len(),
            timestamp: time::OffsetDateTime::now_utc(),
            network_id: None,
        }))
    } else {
        Ok(None)
    }
}