//! `simcore` Unified Command-Line Binary Entrypoint (`main.rs`).

#![forbid(unsafe_code)]

use std::env;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match simcore_cli::run_cli_args(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[simcore error] {err}");
            ExitCode::FAILURE
        }
    }
}
