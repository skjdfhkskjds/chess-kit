use std::env;
use std::process::{Command, ExitCode};

fn main() -> std::io::Result<ExitCode> {
    if !env::args().skip(1).eq(["lint"]) {
        eprintln!("usage: cargo xtask lint");
        return Ok(ExitCode::FAILURE);
    }

    let status = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .args([
            "clippy",
            "--locked",
            "--workspace",
            "--all-targets",
            "--",
            "-Dclippy::correctness",
            "-Dclippy::suspicious",
            "-Dclippy::wildcard_imports",
            "-Dclippy::enum_glob_use",
        ])
        .status()?;

    Ok(ExitCode::from(u8::from(!status.success())))
}
