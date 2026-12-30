use std::env;
use std::fs;
use std::path::Path;
use std::process::Command;

use sha2::{Digest, Sha256};

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn hash_tree(path: &Path, digest: &mut Sha256) {
    let metadata = fs::symlink_metadata(path).unwrap();
    if metadata.is_dir() {
        let mut entries: Vec<_> = fs::read_dir(path)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        entries.sort();
        for entry in entries {
            hash_tree(&entry, digest);
        }
    } else if metadata.is_file() {
        digest.update(path.as_os_str().as_encoded_bytes());
        digest.update([0]);
        digest.update(Sha256::digest(fs::read(path).unwrap()));
    }
}

fn main() {
    // Hash the actual workspace inputs, including uncommitted and new files.
    // Never walk target directories, result archives or the Git object store.
    let mut digest = Sha256::new();
    for input in [
        "Cargo.toml",
        "Cargo.lock",
        "crates",
        "benchmarks",
        "src",
        ".cargo",
    ] {
        let path = Path::new("../../..").join(input);
        println!("cargo:rerun-if-changed={}", path.display());
        hash_tree(&path, &mut digest);
    }

    let head = git(&["rev-parse", "HEAD"]).unwrap_or_else(|| "unversioned".into());
    for name in [
        "HEAD".into(),
        git(&["symbolic-ref", "-q", "HEAD"]).unwrap_or_default(),
    ] {
        if !name.is_empty()
            && let Some(path) = git(&["rev-parse", "--git-path", &name])
        {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    println!("cargo:rustc-env=BENCH_REVISION={head}");
    println!("cargo:rustc-env=BENCH_SOURCE={:x}", digest.finalize());

    let compiler = Command::new(env::var_os("RUSTC").unwrap())
        .arg("-Vv")
        .output()
        .unwrap();
    assert!(compiler.status.success());
    let version = String::from_utf8(compiler.stdout)
        .unwrap()
        .replace('\n', " ");
    println!("cargo:rustc-env=BENCH_RUSTC={version}");
    for key in [
        "TARGET",
        "PROFILE",
        "OPT_LEVEL",
        "DEBUG",
        "CARGO_ENCODED_RUSTFLAGS",
    ] {
        let value = env::var(key).unwrap_or_default();
        println!("cargo:rustc-env=BENCH_{key}={value:?}");
    }
}
