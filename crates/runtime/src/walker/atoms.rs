//! Cursor over a `Vec<Vec<u8>>` atom buffer (the shape
//! [`crate::ledger::AtomBuffer`] exposes). Each `decode_*` consumes
//! one atom; [`AtomCursor::finish`] asserts the cursor reached the
//! end. Mirrors compactc's `compact-types.ts` atom decoders one-for-
//! one.

use super::error::{DecodeError, DecodeResult};

pub struct AtomCursor<'a> {
    atoms: &'a [Vec<u8>],
    pos: usize,
}

impl<'a> AtomCursor<'a> {
    #[must_use]
    pub fn new(atoms: &'a [Vec<u8>]) -> Self {
        Self { atoms, pos: 0 }
    }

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

    pub fn decode_uint_u128(&mut self, byte_len: usize) -> DecodeResult<u128> {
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
        Ok(u128::from_le_bytes(buf))
    }

    pub fn decode_bytes_n(&mut self, n: usize) -> DecodeResult<Vec<u8>> {
        let atom = self.next_atom("bytes")?;
        if atom.len() > n {
            return Err(DecodeError::new(format!(
                "Bytes<{n}> atom is {} bytes, expected ≤ {n}",
                atom.len()
            )));
        }
        let mut out = vec![0u8; n];
        out[..atom.len()].copy_from_slice(atom);
        Ok(out)
    }

    pub fn decode_field(&mut self) -> DecodeResult<[u8; 32]> {
        let v = self.decode_bytes_n(32)?;
        v.as_slice()
            .try_into()
            .map_err(|_| DecodeError::new("Field decoded to ≠32 bytes (invariant broken)"))
    }

    pub fn decode_opaque_string(&mut self) -> DecodeResult<String> {
        let atom = self.next_atom("opaque<string>")?;
        std::str::from_utf8(atom)
            .map(|s| s.to_owned())
            .map_err(|e| DecodeError::new(format!("Opaque<string> not valid UTF-8: {e}")))
    }

    pub fn decode_opaque_bytes(&mut self) -> DecodeResult<Vec<u8>> {
        let atom = self.next_atom("opaque<Uint8Array>")?;
        Ok(atom.to_vec())
    }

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
        let atoms = buf(&[&[0x01u8]]);
        let mut cur = AtomCursor::new(&atoms);
        assert_eq!(cur.decode_uint_u128(8).unwrap(), 1);
        cur.finish().unwrap();
    }

    #[test]
    fn uint_full_width() {
        let atoms = buf(&[&[0xef, 0xbe, 0xad, 0xde]]);
        let mut cur = AtomCursor::new(&atoms);
        assert_eq!(cur.decode_uint_u128(4).unwrap(), 0xdead_beef);
    }

    #[test]
    fn uint_too_wide_atom_errors() {
        let atoms = buf(&[&[0xff; 9]]);
        let mut cur = AtomCursor::new(&atoms);
        let err = cur.decode_uint_u128(8).unwrap_err();
        assert!(format!("{err}").contains("expected ≤ 8"));
    }

    #[test]
    fn bytes_zero_pads_short_atom() {
        let atoms = buf(&[&[0xaa, 0xbb]]);
        let mut cur = AtomCursor::new(&atoms);
        let v = cur.decode_bytes_n(4).unwrap();
        assert_eq!(v, vec![0xaa, 0xbb, 0x00, 0x00]);
    }

    #[test]
    fn opaque_string_round_trips_utf8() {
        let atoms = buf(&["héllo".as_bytes()]);
        let mut cur = AtomCursor::new(&atoms);
        assert_eq!(cur.decode_opaque_string().unwrap(), "héllo");
    }

    #[test]
    fn opaque_bytes_round_trips() {
        let atoms = buf(&[&[1, 2, 3, 4, 5]]);
        let mut cur = AtomCursor::new(&atoms);
        assert_eq!(cur.decode_opaque_bytes().unwrap(), vec![1, 2, 3, 4, 5]);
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
