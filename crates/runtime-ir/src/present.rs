//! A [`RuntimeValue`] as a host language shows it, decided once for
//! every binding: each one (the console, Node, other languages) turns a
//! [`Presented`] into its own values mechanically, so a value reads the
//! same in all of them.
//!
//! The shape follows the declared type, not the magnitude: a `Uint`
//! whose bound fits a JS number is always a number, a wider one and a
//! `Counter` always a big integer, so code reading a value sees one type
//! for it whatever it holds. A circuit returning `[]` answers
//! [`Presented::Undefined`].

use std::collections::BTreeMap;

use crate::ir::{Storage, TypeDescriptor};
use crate::RuntimeValue;

/// The largest integer a JS number (an IEEE double) holds exactly.
pub const MAX_SAFE_INTEGER: u128 = (1 << 53) - 1;

/// A value as a host shows it.
#[derive(Debug, Clone, PartialEq)]
pub enum Presented {
    Undefined,
    Null,
    Bool(bool),
    /// A whole number a double holds exactly.
    Number(f64),
    BigInt { negative: bool, magnitude: u128 },
    Bytes(Vec<u8>),
    String(String),
    Array(Vec<Presented>),
    /// Fields in declaration order.
    Object(Vec<(String, Presented)>),
}

impl Presented {
    /// A big integer for `n`.
    #[must_use]
    pub fn big(n: u128) -> Self {
        Self::BigInt {
            negative: false,
            magnitude: n,
        }
    }

    /// A big integer for signed `n`.
    #[must_use]
    pub fn signed_big(n: i128) -> Self {
        Self::BigInt {
            negative: n < 0,
            magnitude: n.unsigned_abs(),
        }
    }

    /// A whole number: a number when a double holds it exactly, else a
    /// big integer.
    #[must_use]
    pub fn whole(n: u128) -> Self {
        if n <= MAX_SAFE_INTEGER {
            Self::Number(exact_f64(n))
        } else {
            Self::big(n)
        }
    }

    /// An object of `fields`, in order.
    #[must_use]
    pub fn object<K: Into<String>>(fields: impl IntoIterator<Item = (K, Presented)>) -> Self {
        Self::Object(fields.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }
}

/// A value that is not the shape its declared type says.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ShapeError(String);

/// `value` with no declared type: integers by magnitude.
#[must_use]
pub fn plain(value: &RuntimeValue) -> Presented {
    match value {
        RuntimeValue::Null => Presented::Null,
        RuntimeValue::Bool(b) => Presented::Bool(*b),
        RuntimeValue::Int(i) => signed_whole(*i),
        RuntimeValue::Bytes(b) => Presented::Bytes(b.clone()),
        RuntimeValue::String(s) => Presented::String(s.clone()),
        RuntimeValue::Array(items) => Presented::Array(items.iter().map(plain).collect()),
        RuntimeValue::Object(fields) => {
            Presented::Object(fields.iter().map(|(k, v)| (k.clone(), plain(v))).collect())
        },
    }
}

/// `value` shaped by the type it was declared with.
///
/// # Errors
///
/// When `value` is not the shape `descriptor` declares.
pub fn typed(value: &RuntimeValue, descriptor: &TypeDescriptor) -> Result<Presented, ShapeError> {
    match (descriptor, value) {
        (TypeDescriptor::Uint { maxval, .. }, _) => {
            let fits = maxval.as_u128().is_some_and(|max| max <= MAX_SAFE_INTEGER);
            unsigned(value, !fits)
        },
        (TypeDescriptor::Counter, _) => unsigned(value, true),
        (TypeDescriptor::Alias { of, .. } | TypeDescriptor::Cell { of }, _) => typed(value, of),
        (TypeDescriptor::Tuple { types }, RuntimeValue::Null) if types.is_empty() => Ok(Presented::Undefined),
        (TypeDescriptor::Tuple { types }, RuntimeValue::Array(items)) if types.is_empty() && items.is_empty() => {
            Ok(Presented::Undefined)
        },
        (TypeDescriptor::Tuple { types }, RuntimeValue::Array(items)) if types.len() == items.len() => items
            .iter()
            .zip(types)
            .map(|(item, ty)| typed(item, ty))
            .collect::<Result<_, _>>()
            .map(Presented::Array),
        (
            TypeDescriptor::Vector { elt_type: of, .. } | TypeDescriptor::List { of } | TypeDescriptor::Set { of },
            RuntimeValue::Array(items),
        ) => typed_items(items, of),
        (TypeDescriptor::Struct { elements, .. }, RuntimeValue::Object(fields)) => elements
            .iter()
            .map(|element| {
                let field = fields.get(&element.name).unwrap_or(&RuntimeValue::Null);
                Ok((element.name.clone(), typed(field, &element.field_type)?))
            })
            .collect::<Result<_, _>>()
            .map(Presented::Object),
        (TypeDescriptor::Map { value: of, .. }, RuntimeValue::Object(entries)) => typed_record(entries, of),
        (
            TypeDescriptor::Tuple { .. }
            | TypeDescriptor::Vector { .. }
            | TypeDescriptor::List { .. }
            | TypeDescriptor::Set { .. }
            | TypeDescriptor::Struct { .. }
            | TypeDescriptor::Map { .. },
            _,
        ) => Err(ShapeError(format!(
            "{value} does not have the shape of its declared type {descriptor:?}"
        ))),
        _ => Ok(plain(value)),
    }
}

/// A ledger field's value shaped by its declared storage: a `Map` an
/// object keyed by each key's string form, a `Set` or a `List` an array,
/// a Merkle tree its root and height.
///
/// # Errors
///
/// When `value` is not the shape `storage` declares.
pub fn stored(value: &RuntimeValue, storage: &Storage) -> Result<Presented, ShapeError> {
    match (storage, value) {
        (Storage::Counter, _) => unsigned(value, true),
        (Storage::Cell { of }, _) => typed(value, of),
        (Storage::Map { value: of, .. }, RuntimeValue::Object(entries)) => typed_record(entries, of),
        (Storage::Set { of } | Storage::List { of }, RuntimeValue::Array(items)) => typed_items(items, of),
        (Storage::MerkleTree { .. } | Storage::HistoricMerkleTree { .. }, _) => Ok(plain(value)),
        (Storage::Map { .. } | Storage::Set { .. } | Storage::List { .. }, _) => Err(ShapeError(format!(
            "a ledger collection decoded to {value}, which is not its declared shape"
        ))),
    }
}

fn typed_items(items: &[RuntimeValue], of: &TypeDescriptor) -> Result<Presented, ShapeError> {
    items.iter().map(|item| typed(item, of)).collect::<Result<_, _>>().map(Presented::Array)
}

/// A map's entries as an object; an entry with no value (a set's
/// encoding) stays null.
fn typed_record(entries: &BTreeMap<String, RuntimeValue>, of: &TypeDescriptor) -> Result<Presented, ShapeError> {
    entries
        .iter()
        .map(|(key, entry)| {
            let shown = match entry {
                RuntimeValue::Null => Presented::Null,
                other => typed(other, of)?,
            };
            Ok((key.clone(), shown))
        })
        .collect::<Result<_, _>>()
        .map(Presented::Object)
}

/// An unsigned integer, which the decoder answers as `Int` up to `u64`
/// and as its decimal string past it.
fn unsigned(value: &RuntimeValue, big: bool) -> Result<Presented, ShapeError> {
    let n: u128 = match value {
        RuntimeValue::Int(i) => u128::try_from(*i).ok(),
        RuntimeValue::String(s) => s.parse().ok(),
        _ => None,
    }
    .ok_or_else(|| ShapeError(format!("{value} is not an unsigned integer")))?;
    Ok(if big { Presented::big(n) } else { Presented::whole(n) })
}

fn signed_whole(n: i128) -> Presented {
    if n.unsigned_abs() <= MAX_SAFE_INTEGER {
        let magnitude = exact_f64(n.unsigned_abs());
        Presented::Number(if n < 0 { -magnitude } else { magnitude })
    } else {
        Presented::signed_big(n)
    }
}

/// `n` as a double, exact since `n` is at most [`MAX_SAFE_INTEGER`].
fn exact_f64(n: u128) -> f64 {
    let high = u32::try_from(n >> 32).unwrap_or(0);
    let low = u32::try_from(n & 0xffff_ffff).unwrap_or(0);
    f64::from(high) * 4_294_967_296.0 + f64::from(low)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::IntLit;

    fn uint(max: u128) -> TypeDescriptor {
        TypeDescriptor::Uint {
            maxval: IntLit::from_u128(max),
            alignment_bytes: None,
        }
    }

    #[test]
    fn a_uint_takes_its_type_from_its_bound_not_its_value() {
        assert_eq!(typed(&RuntimeValue::Int(5), &uint(255)), Ok(Presented::Number(5.0)));
        assert_eq!(typed(&RuntimeValue::Int(5), &uint(u128::from(u64::MAX))), Ok(Presented::big(5)));
        assert_eq!(typed(&RuntimeValue::Int(5), &TypeDescriptor::Counter), Ok(Presented::big(5)));
        let wide = RuntimeValue::String(u128::MAX.to_string());
        assert_eq!(typed(&wide, &uint(u128::MAX)), Ok(Presented::big(u128::MAX)));
    }

    #[test]
    fn an_empty_tuple_is_undefined_and_a_mismatch_is_named() {
        let unit = TypeDescriptor::Tuple { types: Vec::new() };
        assert_eq!(typed(&RuntimeValue::Null, &unit), Ok(Presented::Undefined));
        assert_eq!(typed(&RuntimeValue::Array(Vec::new()), &unit), Ok(Presented::Undefined));
        let pair = TypeDescriptor::Tuple {
            types: vec![TypeDescriptor::Boolean, TypeDescriptor::Boolean],
        };
        assert!(typed(&RuntimeValue::Bool(true), &pair).is_err());
    }

    #[test]
    fn plain_integers_go_by_magnitude() {
        assert_eq!(plain(&RuntimeValue::Int(-3)), Presented::Number(-3.0));
        let past = i128::try_from(MAX_SAFE_INTEGER).unwrap() + 1;
        assert_eq!(plain(&RuntimeValue::Int(-past)), Presented::signed_big(-past));
    }

    #[test]
    fn a_counter_ledger_field_is_big_and_a_set_entry_stays_null() {
        assert_eq!(stored(&RuntimeValue::Int(2), &Storage::Counter), Ok(Presented::big(2)));
        let map = Storage::Map {
            key: TypeDescriptor::Boolean,
            value: uint(255),
        };
        let entries = RuntimeValue::Object(
            [("a".to_owned(), RuntimeValue::Int(1)), ("b".to_owned(), RuntimeValue::Null)].into_iter().collect(),
        );
        assert_eq!(
            stored(&entries, &map),
            Ok(Presented::object([("a", Presented::Number(1.0)), ("b", Presented::Null)]))
        );
    }
}
