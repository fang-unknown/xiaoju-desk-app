//! Standalone console-subsystem CLI helper for Agent hooks (`hook` / `emit`).
//! On Windows release builds, the main GUI binary uses `windows_subsystem = "windows"`,
//! which detaches stdin/stdout and breaks Claude Code `PermissionRequest` hooks.
//! This dedicated binary intentionally stays on the console subsystem.

#[path = "../hook_cli.rs"]
mod hook_cli;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let _ = hook_cli::run_if_cli_subcommand(&args);
}
