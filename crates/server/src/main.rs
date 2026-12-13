#![forbid(unsafe_code)]

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = lesslands_server::app::config_path(&args)
        .and_then(|path| lesslands_server::app::run(&path));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            lesslands_server::error!("cannot run: {e}");
            ExitCode::FAILURE
        }
    }
}
