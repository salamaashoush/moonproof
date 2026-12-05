//! Where emitted JS came from in the Compact source, read from the
//! `contract/index.js.map` compactc writes beside it. The map points each
//! emitted statement at the Compact statement it compiles, so a lifted
//! ledger operation, emit or `return` can say where it is.

use moonproof_ir::ir::SourceSpan;
use oxc_sourcemap::SourceMap;

use crate::error::{LiftError, Result};

/// The library compactc inlines into every contract; positions inside it
/// say nothing about the contract's own source.
const STANDARD_LIBRARY: &str = "standard-library.compact";

struct Mapping {
    js_line: u32,
    js_col: u32,
    source: u32,
    line: u32,
    col: u32,
}

/// Compact positions for offsets into one emitted `index.js`.
pub(crate) struct Locator<'js> {
    js: &'js str,
    line_starts: Vec<u32>,
    /// Sorted by JS position, as a source map lists them.
    mappings: Vec<Mapping>,
    sources: Vec<Option<String>>,
}

impl<'js> Locator<'js> {
    /// Read `map_json`, the source map of `js`.
    pub(crate) fn new(js: &'js str, map_json: &str) -> Result<Self> {
        let map = SourceMap::from_json_string(map_json)
            .map_err(|e| LiftError::shape("contract/index.js.map", format!("{e:?}")))?;
        let sources = map.get_sources().map(|s| s.map(str::to_owned)).collect();
        let mappings = map
            .get_tokens()
            .filter_map(|t| {
                Some(Mapping {
                    js_line: t.get_dst_line(),
                    js_col: t.get_dst_col(),
                    source: t.get_source_id()?,
                    line: t.get_src_line(),
                    col: t.get_src_col(),
                })
            })
            .collect();
        let line_starts = std::iter::once(0)
            .chain(js.match_indices('\n').map(|(i, _)| i + 1))
            .map(|i| u32::try_from(i).unwrap_or(u32::MAX))
            .collect();
        Ok(Self {
            js,
            line_starts,
            mappings,
            sources,
        })
    }

    /// The Compact files the contract's own code comes from.
    pub(crate) fn sources(&self) -> Vec<String> {
        self.sources
            .iter()
            .flatten()
            .filter(|s| !s.ends_with(STANDARD_LIBRARY))
            .cloned()
            .collect()
    }

    /// Where the Compact statement compiled at byte `offset` of the JS
    /// starts, as a point span; `None` when the map says nothing there
    /// or points into the standard library.
    pub(crate) fn span(&self, offset: u32) -> Option<SourceSpan> {
        let line = self
            .line_starts
            .partition_point(|&s| s <= offset)
            .checked_sub(1)?;
        let start = self.line_starts[line] as usize;
        // Source-map columns count UTF-16 units; oxc offsets count bytes.
        let col = self.js.get(start..offset as usize)?.encode_utf16().count();
        let (line, col) = (u32::try_from(line).ok()?, u32::try_from(col).ok()?);
        // The last mapping at or before the offset, unless that is on an
        // earlier line while this one has its own: compactc maps a
        // statement's expressions, not always its keyword (`return`).
        let next = self
            .mappings
            .partition_point(|m| (m.js_line, m.js_col) <= (line, col));
        let at = match (next.checked_sub(1), self.mappings.get(next)) {
            (Some(before), Some(after))
                if self.mappings[before].js_line < line && after.js_line == line =>
            {
                next
            }
            (Some(before), _) => before,
            (None, Some(after)) if after.js_line == line => next,
            (None, _) => return None,
        };
        let m = &self.mappings[at];
        let file = self.sources.get(m.source as usize)?.clone()?;
        if file.ends_with(STANDARD_LIBRARY) {
            return None;
        }
        Some(SourceSpan {
            file: Some(file),
            start_line: m.line + 1,
            start_col: m.col + 1,
            end_line: m.line + 1,
            end_col: m.col + 1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // JS line 0 col 0 -> x.compact 4:3, line 1 col 0 -> 9:1, line 1 col 2
    // -> the standard library (1-based on the Compact side).
    const MAP: &str = r#"{"version":3,"sources":["x.compact","compiler/standard-library.compact"],"names":[],"mappings":"AAGE;AAKF,ECAA"}"#;

    #[test]
    fn an_offset_takes_the_statement_mapped_before_it() {
        let js = "a;\nb;c";
        let at = Locator::new(js, MAP).expect("map");
        let span = at.span(1).expect("line 0");
        assert_eq!(
            (span.file.as_deref(), span.start_line, span.start_col),
            (Some("x.compact"), 4, 3)
        );
        let span = at.span(3).expect("line 1");
        assert_eq!((span.start_line, span.start_col), (9, 1));
    }

    #[test]
    fn an_unmapped_keyword_takes_its_own_line_over_the_line_before() {
        // JS line 0 col 0 -> 1:1; line 1 is mapped only from col 7 -> 5:3.
        let map = r#"{"version":3,"sources":["x.compact"],"names":[],"mappings":"AAAA;OAIE"}"#;
        let js = "a;\nreturn b;";
        let at = Locator::new(js, map).expect("map");
        let span = at.span(3).expect("the return");
        assert_eq!((span.start_line, span.start_col), (5, 3));
    }

    #[test]
    fn the_standard_library_is_no_place_in_the_contract() {
        let at = Locator::new("a;\nb;c", MAP).expect("map");
        assert!(at.span(5).is_none());
        assert_eq!(at.sources(), ["x.compact"]);
    }
}
