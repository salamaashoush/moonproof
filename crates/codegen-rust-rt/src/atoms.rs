//! Atom walker. Mirrors compactc's `compact/runtime/src/compact-types.ts`
//! `CompactType<A>::fromValue` calls one-for-one, but takes the atom
//! buffer that `runtime::ledger::read_*_atoms` returns instead of an
//! upstream `ocrt.Value`.
//!
//! Codegen-rust emits `AtomCursor::new(&buf)` per ledger field, then
//! one `decode_*` call per descriptor leaf in declaration order, then
//! `finish()` to assert the buffer was fully consumed. Walks happen
//! at runtime; the descriptor itself never crosses the wire.

use crate::decode::{DecodeError, DecodeResult};

/// Cursor over an atom buffer (the `Vec<Vec<u8>>` shape
/// `runtime::ledger` exposes via `AtomBuffer`). Each `decode_*`
/// consumes one atom; `finish` asserts the cursor reached the end.
pub struct AtomCursor<'a> {
    atoms: &'a [Vec<u8>],
    pos: usize,
}

impl<'a> AtomCursor<'a> {
    /// Build a cursor over a borrowed slice of atom byte-buffers.
    /// Caller passes `&buf.atoms` from a `runtime::ledger::AtomBuffer`.
    #[must_use]
    pub fn new(atoms: &'a [Vec<u8>]) -> Self {
        Self { atoms, pos: 0 }
    }

    /// Atoms left in the buffer at the cursor's current position.
    #[must_use]
    pub fn remaining(&self) -> usize {
        self.atoms.len().saturating_sub(self.pos)
    }

    fn next_atom(&mut self, label: &str) -> DecodeResult<&'a [u8]> {
        let atom = self.atoms.get(self.pos).ok_or_else(|| {
            DecodeError::new(format!(
                "atom buffer exhausted decoding `{label}` (cursor={}, atoms={})",
                self.pos,
                self.atoms.len(),
            ))
        })?;
        self.pos += 1;
        Ok(atom.as_slice())
    }

    /// Mirrors `CompactTypeBoolean.fromValue` — atom is 0 bytes
    /// (false) or 1 byte equal to `1` (true).
    pub fn decode_bool(&mut self) -> DecodeResult<bool> {
        let atom = self.next_atom("bool")?;
        match atom {
            [] => Ok(false),
            [1] => Ok(true),
            other => Err(DecodeError::new(format!(
                "expected Boolean atom (0 bytes or [1]), got {other:?}"
            ))),
        }
    }

    /// Mirrors `CompactTypeUnsignedInteger.fromValue(maxValue, length)`.
    /// `byte_len` is the alignment-declared atom length (`length` in
    /// upstream); the atom may be shorter (trailing zeros stripped),
    /// so we left-pad before parsing.
    pub fn decode_uint<T>(&mut self, byte_len: usize) -> DecodeResult<T>
    where
        T: TryFrom<u128>,
        <T as TryFrom<u128>>::Error: std::fmt::Display,
    {
        let atom = self.next_atom("uint")?;
        if atom.len() > byte_len {
            return Err(DecodeError::new(format!(
                "uint atom is {} bytes, expected ≤ {byte_len}",
                atom.len()
            )));
        }
        if byte_len > 16 {
            return Err(DecodeError::new(format!(
                "uint byte_len {byte_len} exceeds u128 capacity"
            )));
        }
        let mut buf = [0u8; 16];
        buf[..atom.len()].copy_from_slice(atom);
        let n = u128::from_le_bytes(buf);
        T::try_from(n)
            .map_err(|e| DecodeError::new(format!("uint {n} doesn't fit target type: {e}")))
    }

    /// Mirrors `CompactTypeBytes.fromValue(length)` — read one atom,
    /// zero-pad to declared `N` if the atom dropped trailing zeros.
    pub fn decode_bytes<const N: usize>(&mut self) -> DecodeResult<[u8; N]> {
        let atom = self.next_atom("bytes")?;
        if atom.len() > N {
            return Err(DecodeError::new(format!(
                "Bytes<{N}> atom is {} bytes, expected ≤ {N}",
                atom.len()
            )));
        }
        let mut out = [0u8; N];
        out[..atom.len()].copy_from_slice(atom);
        Ok(out)
    }

    /// Mirrors `CompactTypeField.fromValue`. Returns the 32-byte LE
    /// representation of the BLS scalar — codegen-emitted code can
    /// hand this straight to a `Fr::from_le_bytes` if the consumer
    /// wants the field-element form.
    pub fn decode_field(&mut self) -> DecodeResult<[u8; 32]> {
        self.decode_bytes::<32>()
    }

    /// Mirrors `CompactTypeOpaqueString.fromValue` — UTF-8 decode of
    /// the next atom.
    pub fn decode_opaque_string(&mut self) -> DecodeResult<String> {
        let atom = self.next_atom("opaque<string>")?;
        std::str::from_utf8(atom)
            .map(|s| s.to_owned())
            .map_err(|e| DecodeError::new(format!("Opaque<string> not valid UTF-8: {e}")))
    }

    /// Mirrors `CompactTypeOpaqueUint8Array.fromValue` — atom bytes
    /// returned verbatim.
    pub fn decode_opaque_bytes(&mut self) -> DecodeResult<Vec<u8>> {
        let atom = self.next_atom("opaque<Uint8Array>")?;
        Ok(atom.to_vec())
    }

    /// Mirrors `CompactTypeEnum.fromValue(max_value, length)`. The
    /// atom packs the variant index LE; `byte_len` is the alignment-
    /// declared width (typically 1 for ≤256 variants). The discriminant
    /// is checked against `max_value` to mirror upstream's bounds
    /// rejection.
    pub fn decode_enum_index(&mut self, byte_len: usize, max_value: u32) -> DecodeResult<u32> {
        let atom = self.next_atom("enum")?;
        if atom.len() > byte_len {
            return Err(DecodeError::new(format!(
                "enum atom is {} bytes, expected ≤ {byte_len}",
                atom.len()
            )));
        }
        let mut buf = [0u8; 4];
        buf[..atom.len()].copy_from_slice(atom);
        let n = u32::from_le_bytes(buf);
        if n > max_value {
            return Err(DecodeError::new(format!(
                "enum discriminant {n} exceeds maxValue={max_value}"
            )));
        }
        Ok(n)
    }

    /// Assert the cursor reached the end. Codegen calls this at the
    /// bottom of every emitted ledger decoder so a descriptor /
    /// on-chain mismatch surfaces immediately rather than silently
    /// truncating a downstream field.
    pub fn finish(self) -> DecodeResult<()> {
        if self.pos < self.atoms.len() {
            return Err(DecodeError::new(format!(
                "atom cursor finished with {} atoms unconsumed (pos={}, total={})",
                self.atoms.len() - self.pos,
                self.pos,
                self.atoms.len(),
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buf(atoms: &[&[u8]]) -> Vec<Vec<u8>> {
        atoms.iter().map(|a| a.to_vec()).collect()
    }

    #[test]
    fn bool_decodes_both_shapes() {
        let atoms = buf(&[&[], &[1u8]]);
        let mut cur = AtomCursor::new(&atoms);
        assert!(!cur.decode_bool().unwrap());
        assert!(cur.decode_bool().unwrap());
        cur.finish().unwrap();
    }

    #[test]
    fn uint_left_pads_short_atom() {
        // u64 atom dropped trailing zeros — atom is [0x01], byte_len = 8.
        let atoms = buf(&[&[0x01u8]]);
        let mut cur = AtomCursor::new(&atoms);
        let n: u64 = cur.decode_uint(8).unwrap();
        assert_eq!(n, 1);
        cur.finish().unwrap();
    }

    #[test]
    fn uint_full_width() {
        // u32 = 0xdeadbeef, LE on the wire.
        let atoms = buf(&[&[0xef, 0xbe, 0xad, 0xde]]);
        let mut cur = AtomCursor::new(&atoms);
        let n: u32 = cur.decode_uint(4).unwrap();
        assert_eq!(n, 0xdead_beef);
    }

    #[test]
    fn uint_too_wide_atom_errors() {
        let atoms = buf(&[&[0xff; 9]]);
        let mut cur = AtomCursor::new(&atoms);
        let err = cur.decode_uint::<u64>(8).unwrap_err();
        assert!(format!("{err}").contains("expected ≤ 8"));
    }

    #[test]
    fn bytes_zero_pads_short_atom() {
        let atoms = buf(&[&[0xaa, 0xbb]]);
        let mut cur = AtomCursor::new(&atoms);
        let arr: [u8; 4] = cur.decode_bytes().unwrap();
        assert_eq!(arr, [0xaa, 0xbb, 0x00, 0x00]);
    }

    #[test]
    fn opaque_string_round_trips_utf8() {
        let atoms = buf(&["héllo".as_bytes()]);
        let mut cur = AtomCursor::new(&atoms);
        let s = cur.decode_opaque_string().unwrap();
        assert_eq!(s, "héllo");
    }

    #[test]
    fn opaque_bytes_round_trips() {
        let atoms = buf(&[&[1, 2, 3, 4, 5]]);
        let mut cur = AtomCursor::new(&atoms);
        let v = cur.decode_opaque_bytes().unwrap();
        assert_eq!(v, vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn enum_index_rejects_above_max() {
        let atoms = buf(&[&[3u8]]);
        let mut cur = AtomCursor::new(&atoms);
        let err = cur.decode_enum_index(1, 1).unwrap_err();
        assert!(format!("{err}").contains("exceeds maxValue=1"));
    }

    #[test]
    fn finish_errors_when_atoms_left_over() {
        let atoms = buf(&[&[1u8], &[2u8]]);
        let mut cur = AtomCursor::new(&atoms);
        let _ = cur.decode_bool();
        let err = cur.finish().unwrap_err();
        assert!(format!("{err}").contains("unconsumed"));
    }

    #[test]
    fn exhaustion_error_carries_label() {
        let atoms: Vec<Vec<u8>> = vec![];
        let mut cur = AtomCursor::new(&atoms);
        let err = cur.decode_bool().unwrap_err();
        assert!(format!("{err}").contains("`bool`"));
    }
}
