#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod hook_cli;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if hook_cli::run_if_cli_subcommand(&args) {
        return;
    }
    xiaoju_desk_app_lib::run();
}
