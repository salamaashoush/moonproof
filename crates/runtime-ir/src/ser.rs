//! Serialize any `T: Serialize` directly into an in-memory [`RuntimeValue`]
//! tree — the symmetric counterpart to [`crate::de::from_runtime_value`].
//!
//! Avoids intermediate `serde_json::Value` allocations and preserves
//! [`RuntimeValue::Bytes`] natively (`is_human_readable() == false`, so
//! byte buffers stay raw bytes rather than being hex-encoded into strings).

use std::collections::BTreeMap;
use std::fmt;

use serde::ser::{
    self, Serialize, SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant,
    SerializeTuple, SerializeTupleStruct, SerializeTupleVariant, Serializer,
};

use crate::value::RuntimeValue;

/// Error from serializing a typed value into a [`RuntimeValue`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToValueError(String);

impl fmt::Display for ToValueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ToValueError {}

impl ser::Error for ToValueError {
    fn custom<T: fmt::Display>(msg: T) -> Self {
        ToValueError(msg.to_string())
    }
}

/// Serialize `value` directly into a [`RuntimeValue`], preserving raw
/// byte strings and avoiding any JSON/CBOR buffer round-trip.
pub fn to_runtime_value<T: Serialize + ?Sized>(value: &T) -> Result<RuntimeValue, ToValueError> {
    value.serialize(RuntimeValueSerializer)
}

struct RuntimeValueSerializer;

impl Serializer for RuntimeValueSerializer {
    type Ok = RuntimeValue;
    type Error = ToValueError;

    type SerializeSeq = SeqSer;
    type SerializeTuple = SeqSer;
    type SerializeTupleStruct = SeqSer;
    type SerializeTupleVariant = TupleVariantSer;
    type SerializeMap = MapSer;
    type SerializeStruct = StructSer;
    type SerializeStructVariant = StructVariantSer;

    fn is_human_readable(&self) -> bool {
        false
    }

    fn serialize_bool(self, v: bool) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::Bool(v))
    }

    fn serialize_i8(self, v: i8) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::Int(i128::from(v)))
    }

    fn serialize_i16(self, v: i16) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::Int(i128::from(v)))
    }

    fn serialize_i32(self, v: i32) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::Int(i128::from(v)))
    }

    fn serialize_i64(self, v: i64) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::Int(i128::from(v)))
    }

    fn serialize_i128(self, v: i128) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::Int(v))
    }

    fn serialize_u8(self, v: u8) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::Int(i128::from(v)))
    }

    fn serialize_u16(self, v: u16) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::Int(i128::from(v)))
    }

    fn serialize_u32(self, v: u32) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::Int(i128::from(v)))
    }

    fn serialize_u64(self, v: u64) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::Int(i128::from(v)))
    }

    fn serialize_u128(self, v: u128) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::from(v))
    }

    fn serialize_f32(self, v: f32) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::String(format!("{v}")))
    }

    fn serialize_f64(self, v: f64) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::String(format!("{v}")))
    }

    fn serialize_char(self, v: char) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::String(v.to_string()))
    }

    fn serialize_str(self, v: &str) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::String(v.to_owned()))
    }

    fn serialize_bytes(self, v: &[u8]) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::Bytes(v.to_vec()))
    }

    fn serialize_none(self) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::Null)
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<RuntimeValue, ToValueError> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::Null)
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::Null)
    }

    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
    ) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::String(variant.to_owned()))
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<RuntimeValue, ToValueError> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<RuntimeValue, ToValueError> {
        let mut map = BTreeMap::new();
        map.insert(variant.to_owned(), value.serialize(self)?);
        Ok(RuntimeValue::Object(map))
    }

    fn serialize_seq(self, len: Option<usize>) -> Result<SeqSer, ToValueError> {
        Ok(SeqSer(Vec::with_capacity(len.unwrap_or(0))))
    }

    fn serialize_tuple(self, len: usize) -> Result<SeqSer, ToValueError> {
        Ok(SeqSer(Vec::with_capacity(len)))
    }

    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        len: usize,
    ) -> Result<SeqSer, ToValueError> {
        Ok(SeqSer(Vec::with_capacity(len)))
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<TupleVariantSer, ToValueError> {
        Ok(TupleVariantSer {
            variant: variant.to_owned(),
            items: Vec::with_capacity(len),
        })
    }

    fn serialize_map(self, _len: Option<usize>) -> Result<MapSer, ToValueError> {
        Ok(MapSer {
            map: BTreeMap::new(),
            next_key: None,
        })
    }

    fn serialize_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<StructSer, ToValueError> {
        Ok(StructSer(BTreeMap::new()))
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _variant_index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<StructVariantSer, ToValueError> {
        Ok(StructVariantSer {
            variant: variant.to_owned(),
            map: BTreeMap::new(),
        })
    }
}

struct SeqSer(Vec<RuntimeValue>);

impl SerializeSeq for SeqSer {
    type Ok = RuntimeValue;
    type Error = ToValueError;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), ToValueError> {
        self.0.push(value.serialize(RuntimeValueSerializer)?);
        Ok(())
    }

    fn end(self) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::Array(self.0))
    }
}

impl SerializeTuple for SeqSer {
    type Ok = RuntimeValue;
    type Error = ToValueError;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), ToValueError> {
        self.0.push(value.serialize(RuntimeValueSerializer)?);
        Ok(())
    }

    fn end(self) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::Array(self.0))
    }
}

impl SerializeTupleStruct for SeqSer {
    type Ok = RuntimeValue;
    type Error = ToValueError;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), ToValueError> {
        self.0.push(value.serialize(RuntimeValueSerializer)?);
        Ok(())
    }

    fn end(self) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::Array(self.0))
    }
}

struct TupleVariantSer {
    variant: String,
    items: Vec<RuntimeValue>,
}

impl SerializeTupleVariant for TupleVariantSer {
    type Ok = RuntimeValue;
    type Error = ToValueError;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), ToValueError> {
        self.items.push(value.serialize(RuntimeValueSerializer)?);
        Ok(())
    }

    fn end(self) -> Result<RuntimeValue, ToValueError> {
        let mut map = BTreeMap::new();
        map.insert(self.variant, RuntimeValue::Array(self.items));
        Ok(RuntimeValue::Object(map))
    }
}

struct MapSer {
    map: BTreeMap<String, RuntimeValue>,
    next_key: Option<String>,
}

impl SerializeMap for MapSer {
    type Ok = RuntimeValue;
    type Error = ToValueError;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), ToValueError> {
        let k = match key.serialize(RuntimeValueSerializer)? {
            RuntimeValue::String(s) => s,
            other => {
                return Err(ToValueError(format!(
                    "RuntimeValue map key must be a string, got {}",
                    other.type_label()
                )));
            }
        };
        self.next_key = Some(k);
        Ok(())
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), ToValueError> {
        let k = self
            .next_key
            .take()
            .ok_or_else(|| ToValueError("serialize_value called before serialize_key".into()))?;
        self.map
            .insert(k, value.serialize(RuntimeValueSerializer)?);
        Ok(())
    }

    fn end(self) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::Object(self.map))
    }
}

struct StructSer(BTreeMap<String, RuntimeValue>);

impl SerializeStruct for StructSer {
    type Ok = RuntimeValue;
    type Error = ToValueError;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), ToValueError> {
        self.0
            .insert(key.to_owned(), value.serialize(RuntimeValueSerializer)?);
        Ok(())
    }

    fn end(self) -> Result<RuntimeValue, ToValueError> {
        Ok(RuntimeValue::Object(self.0))
    }
}

struct StructVariantSer {
    variant: String,
    map: BTreeMap<String, RuntimeValue>,
}

impl SerializeStructVariant for StructVariantSer {
    type Ok = RuntimeValue;
    type Error = ToValueError;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), ToValueError> {
        self.map
            .insert(key.to_owned(), value.serialize(RuntimeValueSerializer)?);
        Ok(())
    }

    fn end(self) -> Result<RuntimeValue, ToValueError> {
        let mut outer = BTreeMap::new();
        outer.insert(self.variant, RuntimeValue::Object(self.map));
        Ok(RuntimeValue::Object(outer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::de::from_runtime_value;
    use crate::ir::{Expression, Statement, TypeDescriptor};

    #[test]
    fn round_trips_bytes_literal_without_hex_degradation() {
        let expr = Expression::Literal {
            value: RuntimeValue::Bytes(vec![0xde, 0xad, 0xbe, 0xef]),
        };
        let rv = to_runtime_value(&expr).unwrap();
        assert_eq!(
            rv.get("value"),
            Some(&RuntimeValue::Bytes(vec![0xde, 0xad, 0xbe, 0xef]))
        );
        let back: Expression = from_runtime_value(&rv).unwrap();
        match back {
            Expression::Literal {
                value: RuntimeValue::Bytes(b),
            } => assert_eq!(b, vec![0xde, 0xad, 0xbe, 0xef]),
            other => panic!("expected raw Bytes literal, got {other:?}"),
        }
    }

    #[test]
    fn round_trips_statement_and_descriptor() {
        let stmt = Statement::Expr {
            value: Expression::Default {
                of_type: TypeDescriptor::Bytes { length: 32 },
            },
        };
        let rv = to_runtime_value(&stmt).unwrap();
        let back: Statement = from_runtime_value(&rv).unwrap();
        assert_eq!(to_runtime_value(&back).unwrap(), rv);
    }
}
