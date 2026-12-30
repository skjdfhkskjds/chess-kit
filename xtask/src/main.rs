use std::env;
use std::process::{Command, ExitCode};

fn main() -> std::io::Result<ExitCode> {
    let mut args = env::args().skip(1);
    let command: &[&str] = match (args.next().as_deref(), args.next()) {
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
