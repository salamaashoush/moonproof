//! `moonproof completions <shell>` — emit a completion script for one
//! shell to stdout. The user pipes the output into the shell's
//! completions directory.

use clap::CommandFactory;
use clap_complete::generate;

use crate::cli::{Cli, CompletionsArgs};

pub fn run(args: &CompletionsArgs) {
    let mut cmd = Cli::command();
    let bin_name = cmd.get_name().to_owned();
    generate(args.shell, &mut cmd, bin_name, &mut std::io::stdout());
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap_complete::Shell;

    #[test]
    fn each_supported_shell_emits_non_empty_script_to_buffer() {
        // Drive the generator directly against an in-memory buffer.
        // If a shell variant ever stops producing output the test
        // catches it before users discover the empty completion.
        for shell in [
            Shell::Bash,
            Shell::Zsh,
            Shell::Fish,
            Shell::PowerShell,
            Shell::Elvish,
        ] {
            let mut buf = Vec::<u8>::new();
            let mut cmd = Cli::command();
            let bin_name = cmd.get_name().to_owned();
            generate(shell, &mut cmd, bin_name, &mut buf);
            assert!(
                !buf.is_empty(),
                "{shell:?} produced an empty completion script"
            );
        }
    }
}
