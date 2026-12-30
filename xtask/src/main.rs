mod style;

use std::env;
use std::io::Result as IoResult;
use std::process::{Command, ExitCode};

fn main() -> IoResult<ExitCode> {
    let mut args = env::args().skip(1);
    let name = args.next();
    let task = (name.as_deref(), args.next());
    if matches!(task, (Some("lint"), None)) {
        let base = env::var("CHESS_KIT_STYLE_BASE").unwrap_or_else(|_| "origin/main".into());
        if let Err(error) = style::run(&base) {
            eprintln!("{error}");
            return Ok(ExitCode::FAILURE);
        }
    }

    let command: &[&str] = match task {
        (Some("lint"), None) => &[
            "clippy",
            "--locked",
            "--workspace",
            "--all-targets",
            "--",
            "-Dclippy::correctness",
            "-Dclippy::suspicious",
            "-Dclippy::wildcard_imports",
            "-Dclippy::enum_glob_use",
        ],
        (Some("test"), None) => &[
            "test",
            "--locked",
            "-p",
            "chess-kit-perft",
            "--release",
            "--test",
            "perft_smoke",
        ],
        _ => {
            eprintln!("usage: cargo xtask <lint|test>");
            return Ok(ExitCode::FAILURE);
        }
    };

    let status = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .args(command)
        .status()?;

    Ok(ExitCode::from(u8::from(!status.success())))
}
