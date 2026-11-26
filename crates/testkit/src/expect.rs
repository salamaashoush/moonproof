//! What a test asserts about a contract call, once for every language's
//! matchers: how much a call moved a balance, whether it emitted an
//! event, and whether a secret shows in what it put on chain.

use crate::chain::CallOutcome;
use crate::effects::{Holder, Token};

/// An event a test looks for: by its standard-library kind
/// (`"UnshieldedMint"`) or by its numeric tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventMatch {
    Kind(String),
    Tag(u32),
}

/// A secret a test checks for in public data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Secret {
    Bytes(Vec<u8>),
    /// Stored as its UTF-8 bytes.
    Text(String),
    /// Stored little-endian.
    Integer(u128),
}

impl CallOutcome {
    /// How much the call moved `holder`'s balance of `token`, summed over
    /// every contract it reached.
    #[must_use]
    pub fn balance_change(&self, holder: Holder, token: Token) -> i128 {
        self.balance_changes
            .iter()
            .filter(|change| change.holder == holder && change.token == token)
            .map(|change| change.delta)
            .sum()
    }

    /// Whether the call emitted an event `event` describes.
    #[must_use]
    pub fn emitted(&self, event: &EventMatch) -> bool {
        self.events.iter().any(|e| match event {
            EventMatch::Kind(kind) => e.kind() == Some(kind.as_str()),
            EventMatch::Tag(tag) => e.tag == *tag,
        })
    }

    /// Whether `secret` shows anywhere in what the call put on chain.
    ///
    /// # Errors
    ///
    /// As [`exposes`].
    pub fn exposes(&self, secret: &Secret) -> Result<bool, String> {
        exposes(&self.public_data, secret)
    }
}

/// Whether `secret`, in the bytes the ledger stores it as, appears in
/// `data`. Trailing zero bytes are dropped, as the ledger drops them from
/// every value it stores.
///
/// # Errors
///
/// When the secret has fewer than 4 significant bytes, which would match
/// by chance.
pub fn exposes(data: &[u8], secret: &Secret) -> Result<bool, String> {
    let mut bytes = match secret {
        Secret::Bytes(bytes) => bytes.clone(),
        Secret::Text(text) => text.as_bytes().to_vec(),
        Secret::Integer(n) => n.to_le_bytes().to_vec(),
    };
    while bytes.last() == Some(&0) {
        bytes.pop();
    }
    if bytes.len() < 4 {
        return Err("a secret shorter than 4 significant bytes would match by chance".to_owned());
    }
    Ok(data.windows(bytes.len()).any(|window| window == bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_matches_by_its_stored_bytes() {
        let data = [9, 9, 0x78, 0x56, 0x34, 0x12, 9];
        assert_eq!(exposes(&data, &Secret::Integer(0x1234_5678)), Ok(true));
        assert_eq!(exposes(&data, &Secret::Integer(0x1234_5679)), Ok(false));
        assert_eq!(
            exposes(b"say hello!", &Secret::Text("hello".to_owned())),
            Ok(true)
        );
        assert!(exposes(&data, &Secret::Integer(7)).is_err());
        assert_eq!(
            exposes(&[1, 2, 3, 4], &Secret::Bytes(vec![1, 2, 3, 4, 0, 0])),
            Ok(true)
        );
    }
}
