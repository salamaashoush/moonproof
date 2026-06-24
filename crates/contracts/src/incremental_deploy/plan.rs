//! Pure bin-packing for an incremental deploy.
//!
//! Given each circuit's verifier-key size and the measured fixed
//! overhead of a deploy / maintenance transaction, decide which
//! circuits ship in the deploy and how the rest group into maintenance
//! batches — so every transaction stays within the byte budget.
//!
//! Kept free of IO and ledger types so it can be exhaustively unit
//! tested with synthetic sizes; the orchestrator supplies the measured
//! overheads.

use crate::error::{ContractRuntimeError, Result};
use crate::types::CircuitId;

/// One circuit's contribution to a transaction's size: its
/// verifier-key byte length, which is what the operations table (deploy)
/// or the `VerifierKeyInsert` update (maintenance) actually carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CircuitWeight {
    pub id: CircuitId,
    pub vk_bytes: usize,
}

/// The byte budget the planner packs against.
#[derive(Debug, Clone, Copy)]
pub struct PackBudget {
    /// Ceiling for any single transaction's projected size. User-facing
    /// knob; defaults to
    /// [`DEFAULT_MAX_TX_BYTES`](super::DEFAULT_MAX_TX_BYTES) and must
    /// stay at or below [`LEDGER_TX_BYTE_LIMIT`](super::LEDGER_TX_BYTE_LIMIT).
    pub max_tx_bytes: usize,
    /// Measured fixed size of a deploy transaction carrying zero
    /// circuits — the ledger state, maintenance authority, intent, and
    /// serialization framing. The orchestrator obtains it by building an
    /// empty-subset deploy tx.
    pub deploy_overhead: usize,
    /// Measured fixed size of a maintenance transaction carrying zero
    /// verifier-key payload — the update framing, signature, and intent.
    pub maintenance_overhead: usize,
}

/// The decided batches. The deploy transaction always happens (it
/// creates the contract and its ledger state); `deploy_batch` is the
/// circuits installed alongside it and may be empty. Each entry of
/// `maintenance_batches` is one follow-up `VerifierKeyInsert`
/// transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeployPlan {
    pub deploy_batch: Vec<CircuitId>,
    pub maintenance_batches: Vec<Vec<CircuitId>>,
}

impl DeployPlan {
    /// Total circuits across deploy + maintenance.
    #[must_use]
    pub fn total_circuits(&self) -> usize {
        self.deploy_batch.len() + self.maintenance_batches.iter().map(Vec::len).sum::<usize>()
    }

    /// Total transactions: the deploy plus one per maintenance batch.
    #[must_use]
    pub fn total_transactions(&self) -> usize {
        1 + self.maintenance_batches.len()
    }

    /// `true` when the whole contract fits in the deploy transaction —
    /// no maintenance passes needed.
    #[must_use]
    pub fn is_single_shot(&self) -> bool {
        self.maintenance_batches.is_empty()
    }
}

/// Pack circuits into a deploy batch + maintenance batches under the
/// budget, largest-first (first-fit-decreasing).
///
/// # Errors
///
/// - [`ContractRuntimeError::Provider`] if `max_tx_bytes` leaves no room
///   for even an empty maintenance transaction
///   (`max_tx_bytes <= maintenance_overhead`), or if some circuit's
///   verifier key alone cannot fit any transaction at this budget.
pub fn plan_incremental_deploy(
    circuits: &[CircuitWeight],
    budget: &PackBudget,
) -> Result<DeployPlan> {
    // Maintenance is the universal path — every circuit can be installed
    // by a maintenance tx, so its capacity gates feasibility. The deploy
    // batch is an optimization that piggybacks circuits onto the deploy
    // when its (larger) overhead leaves room.
    let maint_cap = budget
        .max_tx_bytes
        .checked_sub(budget.maintenance_overhead)
        .filter(|c| *c > 0)
        .ok_or_else(|| ContractRuntimeError::Provider {
            provider: "plan_incremental_deploy",
            message: format!(
                "max_tx_bytes ({}) is not larger than the maintenance-tx overhead ({}); \
                 raise --max-tx-bytes",
                budget.max_tx_bytes, budget.maintenance_overhead,
            ),
        })?;
    // Deploy capacity may legitimately be zero (overhead ≥ budget) — then
    // every circuit ships via maintenance and the deploy carries none.
    let deploy_cap = budget
        .max_tx_bytes
        .saturating_sub(budget.deploy_overhead);

    // Reject any circuit too large for the universal (maintenance) path.
    if let Some(w) = circuits.iter().find(|w| w.vk_bytes > maint_cap) {
        return Err(ContractRuntimeError::Provider {
            provider: "plan_incremental_deploy",
            message: format!(
                "circuit '{}' has a {}-byte verifier key, larger than the per-transaction \
                 capacity of {maint_cap} bytes at max_tx_bytes={}; this circuit cannot be \
                 deployed at this budget — raise --max-tx-bytes",
                w.id.as_str(),
                w.vk_bytes,
                budget.max_tx_bytes,
            ),
        });
    }

    // First-fit-decreasing: largest keys first packs tightest.
    let mut sorted: Vec<&CircuitWeight> = circuits.iter().collect();
    sorted.sort_by(|a, b| {
        b.vk_bytes
            .cmp(&a.vk_bytes)
            .then_with(|| a.id.as_str().cmp(b.id.as_str()))
    });

    // Phase 1 — fill the single deploy batch.
    let mut deploy_batch: Vec<CircuitId> = Vec::new();
    let mut deploy_used = 0usize;
    let mut remaining: Vec<&CircuitWeight> = Vec::new();
    for w in sorted {
        if deploy_cap > 0 && deploy_used + w.vk_bytes <= deploy_cap {
            deploy_used += w.vk_bytes;
            deploy_batch.push(w.id.clone());
        } else {
            remaining.push(w);
        }
    }

    // Phase 2 — first-fit-decreasing the rest into maintenance bins.
    let mut bins: Vec<(usize, Vec<CircuitId>)> = Vec::new();
    for w in remaining {
        match bins
            .iter_mut()
            .find(|(used, _)| *used + w.vk_bytes <= maint_cap)
        {
            Some((used, ids)) => {
                *used += w.vk_bytes;
                ids.push(w.id.clone());
            }
            None => bins.push((w.vk_bytes, vec![w.id.clone()])),
        }
    }

    Ok(DeployPlan {
        deploy_batch,
        maintenance_batches: bins.into_iter().map(|(_, ids)| ids).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(id: &str, vk_bytes: usize) -> CircuitWeight {
        CircuitWeight {
            id: CircuitId::new(id),
            vk_bytes,
        }
    }

    fn budget(max: usize, deploy_oh: usize, maint_oh: usize) -> PackBudget {
        PackBudget {
            max_tx_bytes: max,
            deploy_overhead: deploy_oh,
            maintenance_overhead: maint_oh,
        }
    }

    /// Helper: every batch's packed VK bytes stay within capacity.
    fn assert_within_budget(plan: &DeployPlan, circuits: &[CircuitWeight], b: &PackBudget) {
        let size = |id: &CircuitId| circuits.iter().find(|c| &c.id == id).unwrap().vk_bytes;
        let deploy_sum: usize = plan.deploy_batch.iter().map(|id| size(id)).sum();
        assert!(
            deploy_sum + b.deploy_overhead <= b.max_tx_bytes,
            "deploy batch {deploy_sum}+{} over {}",
            b.deploy_overhead,
            b.max_tx_bytes
        );
        for batch in &plan.maintenance_batches {
            let s: usize = batch.iter().map(|id| size(id)).sum();
            assert!(
                s + b.maintenance_overhead <= b.max_tx_bytes,
                "maintenance batch {s}+{} over {}",
                b.maintenance_overhead,
                b.max_tx_bytes
            );
        }
    }

    #[test]
    fn everything_fits_in_one_deploy_when_budget_is_large() {
        let circuits = vec![w("a", 1000), w("b", 1000), w("c", 1000)];
        let b = budget(1_000_000, 5000, 2000);
        let plan = plan_incremental_deploy(&circuits, &b).unwrap();
        assert!(plan.is_single_shot());
        assert_eq!(plan.deploy_batch.len(), 3);
        assert_eq!(plan.total_transactions(), 1);
        assert_eq!(plan.total_circuits(), 3);
    }

    #[test]
    fn splits_across_deploy_and_maintenance_when_over_budget() {
        // Each VK 1000 bytes. Deploy overhead 800, maintenance 100,
        // budget 2000 → deploy_cap 1200 (1 circuit), maint_cap 1900 (1
        // circuit per batch since 2 would be 2000 > 1900).
        let circuits = vec![w("a", 1000), w("b", 1000), w("c", 1000), w("d", 1000)];
        let b = budget(2000, 800, 100);
        let plan = plan_incremental_deploy(&circuits, &b).unwrap();
        assert_eq!(plan.deploy_batch.len(), 1);
        assert_eq!(plan.maintenance_batches.len(), 3);
        assert_eq!(plan.total_circuits(), 4);
        assert_within_budget(&plan, &circuits, &b);
    }

    #[test]
    fn packs_multiple_small_circuits_per_maintenance_batch() {
        // 10 circuits of 100 bytes. Deploy overhead 950, maint 100,
        // budget 1000 → deploy_cap 50 (none fit), maint_cap 900 (9 per
        // batch). Expect deploy empty, 2 maintenance batches (9 + 1).
        let circuits: Vec<_> = (0..10).map(|i| w(&format!("c{i:02}"), 100)).collect();
        let b = budget(1000, 950, 100);
        let plan = plan_incremental_deploy(&circuits, &b).unwrap();
        assert!(plan.deploy_batch.is_empty());
        assert_eq!(plan.total_circuits(), 10);
        // 9 fit per maintenance batch (900 cap / 100) → 2 batches.
        assert_eq!(plan.maintenance_batches.len(), 2);
        assert_within_budget(&plan, &circuits, &b);
    }

    #[test]
    fn deploy_batch_packs_largest_first() {
        let circuits = vec![w("small", 100), w("big", 1000), w("mid", 500)];
        // Deploy cap = 1500: big(1000)+mid(500) fit, small spills.
        let b = budget(2000, 500, 100);
        let plan = plan_incremental_deploy(&circuits, &b).unwrap();
        assert!(plan.deploy_batch.contains(&CircuitId::new("big")));
        assert!(plan.deploy_batch.contains(&CircuitId::new("mid")));
        assert_within_budget(&plan, &circuits, &b);
    }

    #[test]
    fn errors_when_a_single_vk_exceeds_capacity() {
        let circuits = vec![w("huge", 5000)];
        let b = budget(2000, 800, 100); // maint_cap 1900 < 5000
        let err = plan_incremental_deploy(&circuits, &b).unwrap_err();
        assert!(format!("{err}").contains("huge"), "{err}");
        assert!(format!("{err}").contains("raise --max-tx-bytes"), "{err}");
    }

    #[test]
    fn errors_when_budget_below_maintenance_overhead() {
        let circuits = vec![w("a", 10)];
        let b = budget(100, 50, 100); // max_tx_bytes <= maintenance_overhead
        let err = plan_incremental_deploy(&circuits, &b).unwrap_err();
        assert!(format!("{err}").contains("maintenance-tx overhead"), "{err}");
    }

    #[test]
    fn empty_contract_yields_lone_deploy() {
        let plan = plan_incremental_deploy(&[], &budget(1000, 500, 100)).unwrap();
        assert!(plan.deploy_batch.is_empty());
        assert!(plan.maintenance_batches.is_empty());
        assert_eq!(plan.total_transactions(), 1);
        assert!(plan.is_single_shot());
    }

    #[test]
    fn plan_is_deterministic_for_equal_sizes() {
        let circuits = vec![w("c", 100), w("a", 100), w("b", 100)];
        let b = budget(1000, 950, 100);
        let p1 = plan_incremental_deploy(&circuits, &b).unwrap();
        let p2 = plan_incremental_deploy(&circuits, &b).unwrap();
        assert_eq!(p1, p2);
    }
}
