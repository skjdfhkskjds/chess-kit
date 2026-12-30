use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

static NEXT: AtomicU64 = AtomicU64::new(0);

pub struct Fixture {
    root: PathBuf,
    profile: PathBuf,
    pub run: PathBuf,
}

impl Fixture {
    pub fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "kit-experiment-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        Self {
            profile: root.join("profile.json"),
            run: root.join("run"),
            root,
        }
    }

    pub fn configure(&self, edit: impl FnOnce(&mut Value)) {
        let mut profile: Value = serde_json::from_slice(
            &std::fs::read(repository().join("benchmarks/profiles/smoke.json")).unwrap(),
        )
        .unwrap();
        profile["games"] = 2.into();
        edit(&mut profile);
        std::fs::write(&self.profile, serde_json::to_vec(&profile).unwrap()).unwrap();
    }

    pub fn run(&self) -> Output {
        cli(&[
            "run",
            self.profile.to_str().unwrap(),
            self.run.to_str().unwrap(),
        ])
    }

    pub fn replay(&self) -> Output {
        cli(&["replay", self.run.to_str().unwrap()])
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .unwrap()
        .to_path_buf()
}

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_experiment"))
        .args(args)
        .current_dir(repository())
        .env("CHESS_KIT_CPU", "test-host")
        .output()
        .unwrap()
}

pub fn summary(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}
