#![cfg(unix)]

use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{self, Command, Output};

use chess_kit_bench::{file_digest, register};
use serde_json::{Value, json};

fn cli(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_experiment"))
        .current_dir(dir)
        .env("CHESS_KIT_CPU", "fixture")
        .args(args)
        .output()
        .unwrap()
}

fn success(output: Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn history_checks_binaries_conditions_and_raw_records() {
    let root = env::temp_dir().join(format!("kit-comparison-{}", process::id()));
    fs::create_dir(&root).unwrap();
    let engine = root.join("engine");
    fs::write(
        &engine,
        r#"#!/bin/sh
while read -r line; do
    case "$line" in
        uci) echo 'option name Hash type spin min 1 max 2'; echo uciok;;
        isready) echo readyok;;
        go*) echo bestmove g6g7;;
        quit) exit;;
    esac
done
"#,
    )
    .unwrap();
    fs::set_permissions(&engine, fs::Permissions::from_mode(0o700)).unwrap();
    let entry = register(&root.join("anchor"), &engine, "psqt", "fixture").unwrap();
    register(&root.join("candidate"), &engine, "next", "fixture").unwrap();
    let suite = root.join("holdout");
    fs::write(&suite, "mate\t7k/8/5KQ1/8/8/8/8/8 w - - 0 1\t\n").unwrap();
    fs::write(
        root.join("development"),
        "start\trnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1\t\n",
    )
    .unwrap();
    let plan = json!({
        "anchor_manifest_sha256": file_digest(&root.join("anchor/baseline.json")).unwrap(),
        "candidate_manifest_sha256": file_digest(&root.join("candidate/baseline.json")).unwrap(),
        "profile":"profile","anchor":"anchor","candidate":"candidate",
        "cpu":"fixture","holdout_sha256":file_digest(&suite).unwrap()
    });
    fs::write(root.join("plan"), plan.to_string()).unwrap();
    let mut profile: Value =
        serde_json::from_str(include_str!("../../../../benchmarks/profiles/timed.json")).unwrap();
    profile["openings"] = "development".into();
    profile["reserved"] = "holdout".into();
    for (name, clock) in [("first", 10000), ("second", 20000)] {
        profile["clock_ms"] = clock.into();
        fs::write(root.join("profile"), profile.to_string()).unwrap();
        let result = success(cli(&root, &["compare", "plan", name]));
        assert_eq!(result["wins"], 1);
        assert_eq!(result, success(cli(&root, &["replay", name])));
    }
    assert!(
        !cli(&root, &["history", "mixed", "first", "second"])
            .status
            .success()
    );
    let original = success(cli(&root, &["history", "trend", "first"]));
    assert_eq!(original, success(cli(&root, &["history", "copy", "first"])));
    assert_eq!(
        fs::read(root.join("trend/history.md")).unwrap(),
        fs::read(root.join("copy/history.md")).unwrap()
    );

    assert!(
        !cli(&root, &["history", "duplicate", "first", "first"])
            .status
            .success()
    );

    // A crashed candidate stays visible without receiving a numerical score.
    fs::write(&engine, "#!/bin/sh\nexit 1\n").unwrap();
    register(&root.join("crash"), &engine, "fault", "fixture").unwrap();
    let mut invalid = plan;
    invalid["candidate"] = "crash".into();
    invalid["candidate_manifest_sha256"] = file_digest(&root.join("crash/baseline.json"))
        .unwrap()
        .into();
    fs::write(root.join("fault"), invalid.to_string()).unwrap();
    assert!(
        !cli(&root, &["compare", "fault", "failure"])
            .status
            .success()
    );
    let report = success(cli(&root, &["history", "faults", "second", "failure"]));
    assert_eq!(report["comparisons"][1]["failures"], 1);
    assert!(report["comparisons"][1].get("summary").is_none());

    fs::write(root.join("anchor").join(entry.sha256), b"changed").unwrap();
    assert!(!cli(&root, &["history", "broken", "first"]).status.success());
    assert!(!cli(&root, &["replay", "first"]).status.success());
    fs::remove_dir_all(root).unwrap();
}
