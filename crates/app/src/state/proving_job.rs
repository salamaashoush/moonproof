use uuid::Uuid;

/// Active proving job with progress tracking.
#[derive(Clone, Debug)]
pub struct ProvingJob {
    pub request_id: Uuid,
    pub phase: ProvingPhase,
}

/// Progress phases during proof generation.
#[derive(Clone, Debug, PartialEq)]
pub enum ProvingPhase {
    Queued,
    FetchingSrs { k: u8 },
    Proving { elapsed_ms: u64 },
    Complete { duration_ms: u64, proof_size: usize },
    Failed(String),
}
