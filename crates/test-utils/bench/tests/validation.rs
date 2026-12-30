mod common;

use std::fs;

use serde_json::{Value, json};

use common::{Fixture, summary};

#[test]
fn identical_engines_split_pairs_across_seeds() {
    for seed in [0, 42, 123] {
        let fixture = Fixture::new();
        fixture.configure(|profile| profile["seed"] = seed.into());
        let report = summary(&fixture.run());
        assert_eq!(report["score"], 0.5);
        assert_eq!(report["pairs"], json!([0, 0, 1, 0, 0]));
        let game = |index| -> Value {
            serde_json::from_slice(
                &fs::read(fixture.run.join(format!("game-{index}.json"))).unwrap(),
            )
            .unwrap()
        };
        assert_eq!(game(0)["moves"], game(1)["moves"]);
        assert_eq!(report, summary(&fixture.replay()));
    }
}

#[test]
fn alternate_evaluator_finishes_and_faults_do_not_become_draws() {
    let fixture = Fixture::new();
    fixture.configure(|profile| {
        profile["baseline"] = "psqt".into();
        profile["candidate"] = "noop".into();
    });
    let report = summary(&fixture.run());
    assert_eq!(report, summary(&fixture.replay()));

    let fault = Fixture::new();
    fault.configure(|profile| profile["maximum_plies"] = 1.into());
    assert!(!fault.run().status.success());
    assert!(!fault.run.join("complete.json").exists());
    assert!(!fault.replay().status.success());
}
