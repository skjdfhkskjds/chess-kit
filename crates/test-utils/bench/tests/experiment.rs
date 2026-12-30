mod common;

use serde_json::Value;

use common::{Fixture, summary};

#[test]
fn recorded_experiment_replays_and_refuses_overwrite() {
    let fixture = Fixture::new();
    fixture.configure(|_| {});
    let original = summary(&fixture.run());
    assert_eq!(original, summary(&fixture.replay()));

    let manifest: Value =
        serde_json::from_slice(&std::fs::read(fixture.run.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["schema"], 1);
    assert!(manifest["profile"].is_object());
    for name in [
        "game-0.json",
        "game-1.json",
        "summary.json",
        "complete.json",
    ] {
        assert!(fixture.run.join(name).is_file(), "{name}");
    }

    let before = std::fs::read(fixture.run.join("manifest.json")).unwrap();
    assert!(!fixture.run().status.success());
    assert_eq!(
        before,
        std::fs::read(fixture.run.join("manifest.json")).unwrap()
    );
}

#[test]
fn invalid_limits_fail_before_a_completed_report() {
    for key in ["games", "hash_mb", "memory_mb", "nodes", "depth"] {
        let fixture = Fixture::new();
        fixture.configure(|profile| profile[key] = 0.into());
        assert!(!fixture.run().status.success(), "{key}");
        assert!(!fixture.run.join("complete.json").exists());
    }
}

#[test]
fn replay_rejects_corrupt_games_and_schema() {
    let fixture = Fixture::new();
    fixture.configure(|_| {});
    summary(&fixture.run());
    let game = fixture.run.join("game-0.json");
    let original = std::fs::read(&game).unwrap();
    std::fs::write(&game, b"{}").unwrap();
    assert!(!fixture.replay().status.success());

    std::fs::write(&game, original).unwrap();
    let path = fixture.run.join("manifest.json");
    let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    manifest["schema"] = 999.into();
    std::fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    assert!(!fixture.replay().status.success());
}

#[test]
fn independent_runs_preserve_moves_and_summary() {
    let first = Fixture::new();
    let second = Fixture::new();
    first.configure(|_| {});
    second.configure(|_| {});
    assert_eq!(summary(&first.run()), summary(&second.run()));

    for index in 0..2 {
        let read = |fixture: &Fixture| -> Value {
            serde_json::from_slice(
                &std::fs::read(fixture.run.join(format!("game-{index}.json"))).unwrap(),
            )
            .unwrap()
        };
        assert_eq!(read(&first)["moves"], read(&second)["moves"]);
    }
}

#[test]
fn fallback_retains_total_work_without_a_completed_depth() {
    let fixture = Fixture::new();
    fixture.configure(|profile| profile["nodes"] = 1.into());
    summary(&fixture.run());
    let game: Value =
        serde_json::from_slice(&std::fs::read(fixture.run.join("game-0.json")).unwrap()).unwrap();
    let first = &game["measurements"][0];
    assert_eq!(first["nodes"], 1);
    assert!(first["depth"].is_null());
    assert!(first["elapsed_ns"].is_number());
}
