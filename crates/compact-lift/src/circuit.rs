//! The emitted `Contract` class and its circuit methods' parameters.

use oxc_ast::ast::{Class, Declaration, Function, Program, Statement};

fn class_named(class: &Class<'_>, name: &str) -> bool {
    class.id.as_ref().map(|id| id.name.as_str()) == Some(name)
}

/// The exported `class Contract { … }`.
pub fn find_contract_class<'a, 'p>(program: &'p Program<'a>) -> Option<&'p Class<'a>> {
    for stmt in &program.body {
        match stmt {
            Statement::ClassDeclaration(c) if class_named(c, "Contract") => return Some(c),
            Statement::ExportDeclaration(e) => {
                if let Declaration::ClassDeclaration(c) = &e.declaration
                    && class_named(c, "Contract")
                {
                    return Some(c);
                }
            }
            _ => {}
        }
    }
    None
}

/// Circuit parameter names (the emitted locals, e.g. `key_0`), with the
/// threaded `context` / `partialProofData` dropped. Impure circuits take
/// `(context, partialProofData, …args)`; pure ones take `(…args)`.
pub fn circuit_params(func: &Function<'_>) -> Vec<String> {
    func.params
        .items
        .iter()
        .filter_map(|p| match &p.pattern {
            oxc_ast::ast::BindingPattern::BindingIdentifier(id) => {
                Some(id.name.as_str().to_owned())
            }
            _ => None,
        })
        .filter(|n| n != "context" && n != "partialProofData")
        .collect()
}
