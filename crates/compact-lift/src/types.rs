//! Type helpers shared by the lift.

use moonproof_ir::ir::TypeDescriptor;

#[must_use]
pub fn unwrap_alias(desc: &TypeDescriptor) -> &TypeDescriptor {
    match desc {
        TypeDescriptor::Alias { of, .. } => unwrap_alias(of),
        other => other,
    }
}
