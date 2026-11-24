use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::Program;
use oxc_parser::Parser;
use oxc_span::SourceType;

use crate::error::{LiftError, Result};

/// Parse the stock compactc `contract/index.js` ESM module into an
/// arena-allocated AST. The returned [`Program`] borrows from both
/// `allocator` and `source`, so both must outlive every walk over it.
///
/// `index.js` is machine-generated ESM (`import * as __compactRuntime`,
/// `export class Contract`). A parse error means the input is not a
/// well-formed module — never silently degrade.
pub fn parse_module<'a>(
    allocator: &'a Allocator,
    source: &'a str,
    path: &Path,
) -> Result<Program<'a>> {
    let ret = Parser::new(allocator, source, SourceType::mjs()).parse();
    if ret.fatal_error {
        return Err(LiftError::Parse {
            path: path.to_path_buf(),
            message: "parser hit a fatal error".to_string(),
        });
    }
    if !ret.diagnostics.is_empty() {
        let message = ret
            .diagnostics
            .iter()
            .take(5)
            .map(std::string::ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        return Err(LiftError::Parse {
            path: path.to_path_buf(),
            message,
        });
    }
    Ok(ret.program)
}
