use chrono::{DateTime, Utc};
use tokio::sync::oneshot;
use uuid::Uuid;

use super::proving_job::ProvingPhase;

/// Decision the user makes on a pending proof request.
pub enum ApprovalDecision {
    Approve,
    Reject,
}

/// Status of a proof request in the queue.
#[derive(Clone, Debug, PartialEq)]
pub enum RequestStatus {
    Pending,
    Approved,
    Rejected,
    Proving(ProvingPhase),
    Complete,
    Failed(String),
}

/// Incoming request from the embedded HTTP server, sent via mpsc channel.
pub struct IncomingRequest {
    pub id: Uuid,
    pub received_at: DateTime<Utc>,
    pub circuit_name: String,
    pub circuit_k: Option<u8>,
    pub payload_size: usize,
    pub raw_payload: Vec<u8>,
    pub approval_tx: oneshot::Sender<ApprovalDecision>,
}

/// A proof request displayed in the UI.
///
/// Note: `approval_tx` is held separately in a lookup map since `oneshot::Sender`
/// is not Clone. The UI stores the displayable data here, and the sender in the
/// coroutine's local state.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingProofRequest {
    pub id: Uuid,
    pub received_at: DateTime<Utc>,
    pub circuit_name: String,
    pub circuit_k: Option<u8>,
    pub payload_size: usize,
    pub status: RequestStatus,
}
