//! What a call claimed and moved, in plain types, and how the chain
//! settles it into balances.

use std::collections::BTreeMap;

use moonproof_ledger::coin_structure::coin::{
    PublicAddress, TokenType, UnshieldedTokenType, UserAddress,
};
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::onchain_runtime::context::{ClaimedUnshieldedSpendsKey, Effects};
use moonproof_ledger::Db;

/// A token: unshielded or shielded by its 32-byte type, or Dust.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Token {
    Unshielded([u8; 32]),
    Shielded([u8; 32]),
    Dust,
}

impl Token {
    /// NIGHT, the native unshielded token.
    pub const NIGHT: Self = Self::Unshielded([0; 32]);

    pub(crate) fn from_ledger(token: TokenType) -> Self {
        match token {
            TokenType::Unshielded(t) => Self::Unshielded(t.0 .0),
            TokenType::Shielded(t) => Self::Shielded(t.0 .0),
            TokenType::Dust => Self::Dust,
        }
    }

    pub(crate) fn to_ledger(self) -> TokenType {
        use moonproof_ledger::base_crypto::hash::HashOutput;
        use moonproof_ledger::coin_structure::coin::ShieldedTokenType;
        match self {
            Self::Unshielded(t) => TokenType::Unshielded(UnshieldedTokenType(HashOutput(t))),
            Self::Shielded(t) => TokenType::Shielded(ShieldedTokenType(HashOutput(t))),
            Self::Dust => TokenType::Dust,
        }
    }
}

/// A token's string form: an unshielded type as 64 hex digits (NIGHT is
/// all zeros), `shielded:` and 64 hex digits for a shielded one, `dust`
/// for Dust.
impl std::fmt::Display for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unshielded(t) => f.write_str(&hex(t)),
            Self::Shielded(t) => write!(f, "shielded:{}", hex(t)),
            Self::Dust => f.write_str("dust"),
        }
    }
}

impl std::str::FromStr for Token {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Ok(match text {
            "dust" => Self::Dust,
            other => match other.strip_prefix("shielded:") {
                Some(hex) => Self::Shielded(bytes32(hex)?),
                None => Self::Unshielded(bytes32(other)?),
            },
        })
    }
}

/// 32 bytes from hex, with or without `0x`.
///
/// # Errors
///
/// When `text` is not hex or not 32 bytes of it.
pub fn bytes32(text: &str) -> Result<[u8; 32], String> {
    let text = text.strip_prefix("0x").unwrap_or(text);
    if text.len() != 64 {
        return Err(format!("expected 64 hex digits, got `{text}`"));
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16)
            .map_err(|e| format!("`{text}` is not hex: {e}"))?;
    }
    Ok(out)
}

/// Who holds a balance: a user by their 32-byte address, or a contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Holder {
    User([u8; 32]),
    Contract([u8; 32]),
}

impl Holder {
    fn from_ledger(address: PublicAddress) -> Self {
        match address {
            PublicAddress::User(UserAddress(h)) => Self::User(h.0),
            PublicAddress::Contract(ContractAddress(h)) => Self::Contract(h.0),
        }
    }
}

/// A call of another contract the call claimed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedCall {
    /// Its position among the caller's calls.
    pub sequence: u64,
    pub address: [u8; 32],
    /// The hash of the callee's entry point.
    pub entry_point: [u8; 32],
}

/// The effects of one call, as the ledger checks them against the
/// transaction carrying it. Collections are in a stable order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallEffects {
    /// Nullifiers of the contract's shielded coins the call spent.
    pub claimed_nullifiers: Vec<[u8; 32]>,
    /// Commitments of shielded coins the contract received.
    pub claimed_shielded_receives: Vec<[u8; 32]>,
    /// Commitments of shielded coins the contract sent.
    pub claimed_shielded_spends: Vec<[u8; 32]>,
    pub claimed_contract_calls: Vec<ClaimedCall>,
    /// Shielded tokens minted, by domain separator.
    pub shielded_mints: Vec<([u8; 32], u64)>,
    /// Unshielded tokens minted, by domain separator.
    pub unshielded_mints: Vec<([u8; 32], u64)>,
    /// Unshielded value the contract took in, by token.
    pub unshielded_inputs: Vec<(Token, u128)>,
    /// Unshielded value the contract paid out, by token.
    pub unshielded_outputs: Vec<(Token, u128)>,
    /// Unshielded value paid to each recipient, by token.
    pub claimed_unshielded_spends: Vec<(Token, Holder, u128)>,
}

impl CallEffects {
    pub(crate) fn from_ledger(effects: &Effects<Db>) -> Self {
        let mut out = Self {
            claimed_nullifiers: effects.claimed_nullifiers.iter().map(|n| n.0 .0).collect(),
            claimed_shielded_receives: effects
                .claimed_shielded_receives
                .iter()
                .map(|c| c.0 .0)
                .collect(),
            claimed_shielded_spends: effects
                .claimed_shielded_spends
                .iter()
                .map(|c| c.0 .0)
                .collect(),
            claimed_contract_calls: effects
                .claimed_contract_calls
                .iter()
                .map(|call| ClaimedCall {
                    sequence: call.0,
                    address: call.1 .0 .0,
                    entry_point: call.2 .0,
                })
                .collect(),
            shielded_mints: effects
                .shielded_mints
                .iter()
                .map(|e| (e.0 .0, *e.1))
                .collect(),
            unshielded_mints: effects
                .unshielded_mints
                .iter()
                .map(|e| (e.0 .0, *e.1))
                .collect(),
            unshielded_inputs: effects
                .unshielded_inputs
                .iter()
                .map(|e| (Token::from_ledger(*e.0), *e.1))
                .collect(),
            unshielded_outputs: effects
                .unshielded_outputs
                .iter()
                .map(|e| (Token::from_ledger(*e.0), *e.1))
                .collect(),
            claimed_unshielded_spends: effects
                .claimed_unshielded_spends
                .iter()
                .map(|e| {
                    let ClaimedUnshieldedSpendsKey(token, holder) = *e.0;
                    (Token::from_ledger(token), Holder::from_ledger(holder), *e.1)
                })
                .collect(),
        };
        out.claimed_nullifiers.sort_unstable();
        out.claimed_shielded_receives.sort_unstable();
        out.claimed_shielded_spends.sort_unstable();
        out.claimed_contract_calls.sort_by_key(|c| c.sequence);
        out.shielded_mints.sort_unstable();
        out.unshielded_mints.sort_unstable();
        out.unshielded_inputs.sort_unstable();
        out.unshielded_outputs.sort_unstable();
        out.claimed_unshielded_spends.sort_unstable();
        out
    }
}

/// One holder's balance of one token, before and after a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BalanceChange {
    pub holder: Holder,
    pub token: Token,
    /// The change: positive when the holder gained.
    pub delta: i128,
}

/// How a transaction's unshielded effects settle, per token, over every
/// contract call in it (the root and each callee):
///
/// - each contract gains its `unshielded_inputs` and loses its
///   `unshielded_outputs`;
/// - each `claimed_unshielded_spends` recipient gains what it names;
/// - mints and the contracts' outputs are what the calls bring in; what
///   the contracts take in and the users receive beyond that, the caller
///   pays from their own balance, as a transaction's unshielded inputs
///   would. A spend to a contract lands through that contract's own
///   inputs.
///
/// `Err` names the first balance that would go negative, which the
/// ledger rejects as an overspend.
pub(crate) fn settle(
    calls: &[([u8; 32], &CallEffects)],
    caller: [u8; 32],
    mint_token: impl Fn([u8; 32], [u8; 32]) -> Token,
    balance_of: impl Fn(Holder, Token) -> u128,
) -> Result<Vec<BalanceChange>, String> {
    let mut sources: BTreeMap<Token, i128> = BTreeMap::new();
    let mut deltas: BTreeMap<(Holder, Token), i128> = BTreeMap::new();
    for (contract, effects) in calls {
        settle_one(effects, *contract, &mint_token, &mut sources, &mut deltas)?;
    }
    for (token, left) in sources {
        if left < 0 {
            *deltas.entry((Holder::User(caller), token)).or_default() += left;
        }
    }
    let mut changes = Vec::new();
    for ((holder, token), delta) in deltas {
        if delta == 0 {
            continue;
        }
        let before = i128::try_from(balance_of(holder, token))
            .map_err(|_| "a balance past i128".to_owned())?;
        if before + delta < 0 {
            return Err(format!(
                "{} would overspend {}: holds {before}, the call needs {}",
                describe_holder(holder),
                describe_token(token),
                -delta
            ));
        }
        changes.push(BalanceChange {
            holder,
            token,
            delta,
        });
    }
    Ok(changes)
}

fn settle_one(
    effects: &CallEffects,
    contract: [u8; 32],
    mint_token: &impl Fn([u8; 32], [u8; 32]) -> Token,
    sources: &mut BTreeMap<Token, i128>,
    deltas: &mut BTreeMap<(Holder, Token), i128>,
) -> Result<(), String> {
    let me = Holder::Contract(contract);
    for (domain_sep, amount) in &effects.unshielded_mints {
        *sources
            .entry(mint_token(contract, *domain_sep))
            .or_default() += i128::from(*amount);
    }
    for (token, amount) in &effects.unshielded_inputs {
        let amount = signed(*amount)?;
        *deltas.entry((me, *token)).or_default() += amount;
        *sources.entry(*token).or_default() -= amount;
    }
    for (token, amount) in &effects.unshielded_outputs {
        let amount = signed(*amount)?;
        *deltas.entry((me, *token)).or_default() -= amount;
        *sources.entry(*token).or_default() += amount;
    }
    for (token, holder, amount) in &effects.claimed_unshielded_spends {
        let amount = signed(*amount)?;
        if let Holder::User(_) = holder {
            *deltas.entry((*holder, *token)).or_default() += amount;
            *sources.entry(*token).or_default() -= amount;
        }
    }
    Ok(())
}

fn signed(amount: u128) -> Result<i128, String> {
    i128::try_from(amount)
        .map_err(|_| format!("an amount of {amount} is past what the chain tracks"))
}

fn describe_holder(holder: Holder) -> String {
    match holder {
        Holder::User(a) => format!("user {}", hex(&a)),
        Holder::Contract(a) => format!("contract {}", hex(&a)),
    }
}

fn describe_token(token: Token) -> String {
    match token {
        Token::NIGHT => "NIGHT".to_owned(),
        Token::Unshielded(t) => format!("unshielded token {}", hex(&t)),
        Token::Shielded(t) => format!("shielded token {}", hex(&t)),
        Token::Dust => "DUST".to_owned(),
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTRACT: [u8; 32] = [1; 32];
    const CALLER: [u8; 32] = [2; 32];
    const OTHER: [u8; 32] = [3; 32];
    const MINTED: Token = Token::Unshielded([9; 32]);

    fn settle_with(
        effects: &CallEffects,
        balances: &[(Holder, Token, u128)],
    ) -> Result<Vec<BalanceChange>, String> {
        settle(
            &[(CONTRACT, effects)],
            CALLER,
            |_, _| MINTED,
            |holder, token| {
                balances
                    .iter()
                    .find(|(h, t, _)| *h == holder && *t == token)
                    .map_or(0, |(_, _, b)| *b)
            },
        )
    }

    #[test]
    fn a_mint_to_the_contract_lands_in_its_balance_and_costs_the_caller_nothing() {
        let effects = CallEffects {
            unshielded_mints: vec![([7; 32], 50)],
            unshielded_inputs: vec![(MINTED, 50)],
            ..CallEffects::default()
        };
        let changes = settle_with(&effects, &[]).unwrap();
        assert_eq!(
            changes,
            [BalanceChange {
                holder: Holder::Contract(CONTRACT),
                token: MINTED,
                delta: 50
            }]
        );
    }

    #[test]
    fn a_payout_moves_the_contracts_balance_to_the_recipient() {
        let effects = CallEffects {
            unshielded_outputs: vec![(Token::NIGHT, 30)],
            claimed_unshielded_spends: vec![(Token::NIGHT, Holder::User(OTHER), 30)],
            ..CallEffects::default()
        };
        let mut changes =
            settle_with(&effects, &[(Holder::Contract(CONTRACT), Token::NIGHT, 100)]).unwrap();
        changes.sort_by_key(|c| c.holder);
        assert_eq!(
            changes,
            [
                BalanceChange {
                    holder: Holder::User(OTHER),
                    token: Token::NIGHT,
                    delta: 30
                },
                BalanceChange {
                    holder: Holder::Contract(CONTRACT),
                    token: Token::NIGHT,
                    delta: -30
                },
            ]
        );
    }

    #[test]
    fn a_deposit_is_paid_by_the_caller() {
        let effects = CallEffects {
            unshielded_inputs: vec![(Token::NIGHT, 40)],
            ..CallEffects::default()
        };
        let mut changes =
            settle_with(&effects, &[(Holder::User(CALLER), Token::NIGHT, 100)]).unwrap();
        changes.sort_by_key(|c| c.holder);
        assert_eq!(
            changes,
            [
                BalanceChange {
                    holder: Holder::User(CALLER),
                    token: Token::NIGHT,
                    delta: -40
                },
                BalanceChange {
                    holder: Holder::Contract(CONTRACT),
                    token: Token::NIGHT,
                    delta: 40
                },
            ]
        );
    }

    #[test]
    fn paying_out_more_than_the_contract_holds_is_an_overspend() {
        let effects = CallEffects {
            unshielded_outputs: vec![(Token::NIGHT, 30)],
            claimed_unshielded_spends: vec![(Token::NIGHT, Holder::User(OTHER), 30)],
            ..CallEffects::default()
        };
        let error =
            settle_with(&effects, &[(Holder::Contract(CONTRACT), Token::NIGHT, 10)]).unwrap_err();
        assert!(error.contains("would overspend NIGHT"), "{error}");
    }

    #[test]
    fn a_deposit_the_caller_cannot_cover_is_an_overspend() {
        let effects = CallEffects {
            unshielded_inputs: vec![(Token::NIGHT, 40)],
            ..CallEffects::default()
        };
        let error = settle_with(&effects, &[]).unwrap_err();
        assert!(
            error.starts_with(&format!("user {}", hex(&CALLER))),
            "{error}"
        );
    }

    #[test]
    fn value_one_contract_pays_another_moves_between_them() {
        const CALLEE: [u8; 32] = [4; 32];
        let paying = CallEffects {
            unshielded_outputs: vec![(Token::NIGHT, 25)],
            claimed_unshielded_spends: vec![(Token::NIGHT, Holder::Contract(CALLEE), 25)],
            ..CallEffects::default()
        };
        let receiving = CallEffects {
            unshielded_inputs: vec![(Token::NIGHT, 25)],
            ..CallEffects::default()
        };
        let mut changes = settle(
            &[(CONTRACT, &paying), (CALLEE, &receiving)],
            CALLER,
            |_, _| MINTED,
            |holder, _| u128::from(holder == Holder::Contract(CONTRACT)) * 100,
        )
        .unwrap();
        changes.sort_by_key(|c| c.holder);
        assert_eq!(
            changes,
            [
                BalanceChange {
                    holder: Holder::Contract(CONTRACT),
                    token: Token::NIGHT,
                    delta: -25
                },
                BalanceChange {
                    holder: Holder::Contract(CALLEE),
                    token: Token::NIGHT,
                    delta: 25
                },
            ]
        );
    }
}
