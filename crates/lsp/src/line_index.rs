//! Exact UTF-8 byte offset ↔ LSP UTF-16 `(line, character)` coordinate mapping.
//!
//! Compact files frequently contain multi-byte UTF-8 characters in comments
//! (e.g. `──`, `≥`, `→`), while Tree-sitter reports UTF-8 byte columns and LSP
//! mandates UTF-16 code-unit columns. Converting every span through [`LineIndex`]
//! prevents column drift across diagnostics, hover, rename, and semantic tokens.

use tower_lsp_server::ls_types::{Position, Range};
use tree_sitter::Node;

/// Precomputed line-start byte offsets for a source document.
#[derive(Debug, Clone)]
pub struct LineIndex {
    line_starts: Vec<usize>,
    len: usize,
}

impl LineIndex {
    /// Build a line index over `text`.
    #[must_use]
    pub fn new(text: &str) -> Self {
        let mut line_starts = vec![0];
        for (idx, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(idx + 1);
            }
        }
        Self {
            line_starts,
            len: text.len(),
        }
    }

    /// Number of lines in the document (at least 1).
    #[must_use]
    pub fn line_count(&self) -> u32 {
        u32::try_from(self.line_starts.len()).unwrap_or(u32::MAX)
    }

    /// Convert a UTF-8 byte offset into an LSP UTF-16 [`Position`].
    #[must_use]
    pub fn position(&self, text: &str, byte_offset: usize) -> Position {
        let offset = byte_offset.min(self.len);
        let line_idx = match self.line_starts.binary_search(&offset) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        let line_start = self.line_starts[line_idx];
        let slice = text.get(line_start..offset).unwrap_or("");
        let utf16_col: usize = slice.chars().map(char::len_utf16).sum();
        Position::new(
            u32::try_from(line_idx).unwrap_or(u32::MAX),
            u32::try_from(utf16_col).unwrap_or(u32::MAX),
        )
    }

    /// Convert an LSP UTF-16 [`Position`] into a UTF-8 byte offset within `text`.
    #[must_use]
    pub fn offset(&self, text: &str, pos: Position) -> Option<usize> {
        let line_idx = usize::try_from(pos.line).ok()?;
        let line_start = *self.line_starts.get(line_idx)?;
        let line_end = self
            .line_starts
            .get(line_idx + 1)
            .copied()
            .unwrap_or(self.len);
        let line_str = text.get(line_start..line_end)?;
        let target_utf16 = usize::try_from(pos.character).ok()?;

        let mut utf16_acc = 0usize;
        for (rel_byte, ch) in line_str.char_indices() {
            if utf16_acc >= target_utf16 || ch == '\n' || ch == '\r' {
                return Some(line_start + rel_byte);
            }
            utf16_acc += ch.len_utf16();
        }
        Some(line_start + line_str.trim_end_matches(['\r', '\n']).len())
    }

    /// Convert a 1-based `(line, char_col)` location reported by `compactc`
    /// into a UTF-8 byte offset (treating `char_col` as 1-based Unicode scalar
    /// index, which is what Chez Scheme's source-location tracker emits).
    #[must_use]
    pub fn offset_from_1based_char(&self, text: &str, line_1: u32, col_1: u32) -> usize {
        let line_idx = usize::try_from(line_1.saturating_sub(1)).unwrap_or(0);
        let Some(&line_start) = self.line_starts.get(line_idx) else {
            return self.len;
        };
        let line_end = self
            .line_starts
            .get(line_idx + 1)
            .copied()
            .unwrap_or(self.len);
        let line_str = text.get(line_start..line_end).unwrap_or("");
        let target_chars = usize::try_from(col_1.saturating_sub(1)).unwrap_or(0);
        for (i, (rel_byte, ch)) in line_str.char_indices().enumerate() {
            if i == target_chars || ch == '\n' || ch == '\r' {
                return line_start + rel_byte;
            }
        }
        line_start + line_str.trim_end_matches(['\r', '\n']).len()
    }

    /// Convert a Tree-sitter [`Node`] byte span into an exact LSP UTF-16 [`Range`].
    #[must_use]
    pub fn node_range(&self, text: &str, node: Node<'_>) -> Range {
        Range::new(
            self.position(text, node.start_byte()),
            self.position(text, node.end_byte()),
        )
    }

    /// Full-document LSP range covering all bytes of `text`.
    #[must_use]
    pub fn full_range(&self, text: &str) -> Range {
        Range::new(Position::new(0, 0), self.position(text, self.len))
    }

    /// End UTF-16 column of a 0-based line (excluding trailing `\r`/`\n`).
    #[must_use]
    pub fn line_end_utf16(&self, text: &str, line_zero_based: u32) -> u32 {
        let Ok(line_idx) = usize::try_from(line_zero_based) else {
            return 0;
        };
        let Some(&line_start) = self.line_starts.get(line_idx) else {
            return 0;
        };
        let line_end = self
            .line_starts
            .get(line_idx + 1)
            .copied()
            .unwrap_or(self.len);
        let line_str = text
            .get(line_start..line_end)
            .unwrap_or("")
            .trim_end_matches(['\r', '\n']);
        let cols: usize = line_str.chars().map(char::len_utf16).sum();
        u32::try_from(cols).unwrap_or(u32::MAX)
    }

    /// Convert a UTF-8 byte offset into a Tree-sitter [`tree_sitter::Point`]
    /// (0-based row and UTF-8 byte column).
    #[must_use]
    pub fn ts_point(&self, byte_offset: usize) -> tree_sitter::Point {
        let offset = byte_offset.min(self.len);
        let row = match self.line_starts.binary_search(&offset) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        let col = offset.saturating_sub(self.line_starts[row]);
        tree_sitter::Point::new(row, col)
    }
}

/// Apply an LSP incremental (or full) text change to `text`, returning the
/// corresponding [`tree_sitter::InputEdit`] when a ranged edit was applied.
pub fn apply_lsp_change(
    text: &mut String,
    index: &LineIndex,
    range: Option<Range>,
    new_text: &str,
) -> Option<tree_sitter::InputEdit> {
    let Some(range) = range else {
        text.clear();
        text.push_str(new_text);
        return None;
    };

    let start_byte = index.offset(text, range.start)?;
    let old_end_byte = index.offset(text, range.end)?;
    if start_byte > old_end_byte || old_end_byte > text.len() {
        return None;
    }

    let start_position = index.ts_point(start_byte);
    let old_end_position = index.ts_point(old_end_byte);
    let new_end_byte = start_byte + new_text.len();

    let new_end_position = if let Some(last_nl) = new_text.rfind('\n') {
        let added_rows = new_text.bytes().filter(|&b| b == b'\n').count();
        tree_sitter::Point::new(
            start_position.row + added_rows,
            new_text.len() - last_nl - 1,
        )
    } else {
        tree_sitter::Point::new(start_position.row, start_position.column + new_text.len())
    };

    text.replace_range(start_byte..old_end_byte, new_text);

    Some(tree_sitter::InputEdit {
        start_byte,
        old_end_byte,
        new_end_byte,
        start_position,
        old_end_position,
        new_end_position,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_multibyte_utf8_comments_accurately() {
        // Box-drawing characters (`─` = 3 bytes UTF-8, 1 code unit UTF-16) and emoji (`🦉` = 4 bytes, 2 UTF-16).
        let text = "// ── Vault 🦉 ──\nexport ledger count: Counter;\n";
        let idx = LineIndex::new(text);

        let emoji_start = text.find('🦉').unwrap();
        let pos = idx.position(text, emoji_start);
        assert_eq!(pos, Position::new(0, 12));
        assert_eq!(idx.offset(text, pos), Some(emoji_start));

        let after_emoji = emoji_start + '🦉'.len_utf8();
        let pos_after = idx.position(text, after_emoji);
        assert_eq!(pos_after, Position::new(0, 14)); // surrogate pair = 2 UTF-16 units
        assert_eq!(idx.offset(text, pos_after), Some(after_emoji));

        let count_byte = text.find("count").unwrap();
        let count_pos = idx.position(text, count_byte);
        assert_eq!(count_pos, Position::new(1, 14));
        assert_eq!(idx.offset(text, count_pos), Some(count_byte));
    }
}
