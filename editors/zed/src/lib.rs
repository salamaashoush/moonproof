#![forbid(unsafe_code)]

use zed_extension_api::{self as zed, settings::LspSettings, LanguageServerId, Result, Worktree};

const SERVER_ID: &str = "moonproof-lsp";
const BINARY_NAME: &str = "moonproof";

struct MoonproofExtension;

impl zed::Extension for MoonproofExtension {
    fn new() -> Self {
        Self
    }

    fn language_server_command(
        &mut self,
        language_server_id: &LanguageServerId,
        worktree: &Worktree,
    ) -> Result<zed::Command> {
        let server_name = if language_server_id.as_ref().is_empty() {
            SERVER_ID
        } else {
            language_server_id.as_ref()
        };

        let lsp_settings = LspSettings::for_worktree(server_name, worktree).ok();
        let binary_settings = lsp_settings.as_ref().and_then(|s| s.binary.as_ref());

        let command = if let Some(path) = binary_settings.and_then(|b| b.path.clone()) {
            path
        } else {
            worktree.which(BINARY_NAME).ok_or_else(|| {
                "Could not find `moonproof` on PATH. Install the Moonproof CLI or configure `lsp.moonproof-lsp.binary.path` in Zed settings.".to_owned()
            })?
        };

        let args = binary_settings
            .and_then(|b| b.arguments.clone())
            .unwrap_or_else(|| vec!["lsp".to_owned()]);

        let mut env = worktree.shell_env();
        if let Some(extra_env) = binary_settings.and_then(|b| b.env.as_ref()) {
            for (k, v) in extra_env {
                env.push((k.clone(), v.clone()));
            }
        }

        Ok(zed::Command { command, args, env })
    }
}

zed::register_extension!(MoonproofExtension);
