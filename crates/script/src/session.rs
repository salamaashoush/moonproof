//! The realm's session: the core [`moonproof_session::session::Session`],
//! shared by every host fn.

use std::sync::Arc;

use crate::ScriptOptions;

pub type Session = Arc<moonproof_session::session::Session>;

/// The session `options` describe.
pub fn new(options: &ScriptOptions) -> Session {
    Arc::new(moonproof_session::session::Session::new(options.network.clone(), options.wallet.clone()))
}
