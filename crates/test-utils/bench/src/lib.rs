mod registry;

use std::env;
use std::fs::{File, read_to_string};
use std::io;
use std::path::Path;
use std::process::Command;

use sha2::{Digest, Sha256};

pub use registry::{Baseline, register, verify};

/// `BUILD` identifies the compiled artifact independently of the launch directory.
pub const BUILD: &str = concat!(
    "revision=",
    env!("BENCH_REVISION"),
    " source_sha256=",
    env!("BENCH_SOURCE"),
    " compiler=",
    env!("BENCH_RUSTC"),
    " target=",
    env!("BENCH_TARGET"),
    " profile=",
    env!("BENCH_PROFILE"),
    " opt_level=",
    env!("BENCH_OPT_LEVEL"),
    " debug=",
    env!("BENCH_DEBUG"),
    " flags=",
    env!("BENCH_CARGO_ENCODED_RUSTFLAGS")
);

/// `file_digest` hashes an executable or dataset.
///
/// @param: path - input file
/// @return: lowercase SHA-256 digest or I/O error
pub fn file_digest(path: &Path) -> io::Result<String> {
    let mut digest = Sha256::new();
    io::copy(&mut File::open(path)?, &mut digest)?;
    Ok(format!("{:x}", digest.finalize()))
}

/// `cpu_model` obtains a local CPU identifier for comparing timing results.
///
/// @return: host CPU name or a diagnostic requiring explicit configuration
pub fn cpu_model() -> Result<String, String> {
    let configured = env::var("CHESS_KIT_CPU").ok();
    let model = configured.or_else(|| {
        if cfg!(target_os = "macos") {
            let output = Command::new("/usr/sbin/sysctl")
                .args(["-n", "machdep.cpu.brand_string"])
                .output()
                .ok()?;
            output
                .status
                .success()
                .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        } else {
            read_to_string("/proc/cpuinfo")
                .ok()?
                .lines()
                .find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    (key.trim() == "model name").then(|| value.trim().to_owned())
                })
        }
    });
    model
        .filter(|m| !m.trim().is_empty() && !m.contains(['\r', '\n', '\t']))
        .ok_or_else(|| "set CHESS_KIT_CPU to the host CPU model".into())
}
