mod common;

use std::fs;

use serde_json::{Value, json};

use common::{Fixture, summary};

#[test]
fn worker_budgets_are_checked_before_dispatch() {
    for workers in [0, 2, 129] {
        let fixture = Fixture::new();
        fixture.configure(|p| {
            p["workers"] = workers.into();
            p["memory_mb"] = 2.into();
        });
        assert!(!fixture.run().status.success());
        assert!(!fixture.run.exists());
    }
}

#[test]
fn parallel_crossing_preserves_the_serial_prefix_and_seals_surplus() {
    let mut serial = None;
    for workers in [1, 2] {
        let fixture = Fixture::new();
        fixture.configure(|p| {
            p["workers"] = workers.into();
            p["games"] = 4.into();
            p["sprt"] = json!({"elo0":0,"elo1":1000,"maximum_pairs":2,"alpha":0.05,"beta":0.05});
        });
        let report = summary(&fixture.run());
        assert_eq!(report["games"], 2);
        assert_eq!(report, summary(&fixture.replay()));
        let moves = [0, 1].map(|i| {
            let game: Value = serde_json::from_slice(
                &fs::read(fixture.run.join(format!("game-{i}.json"))).unwrap(),
            )
            .unwrap();
            game["moves"].clone()
        });
        if workers == 1 {
            serial = Some((report, moves));
        } else {
            assert_eq!(serial, Some((report, moves)));
            assert!(!fixture.run.join("game-2.json").exists());
            fs::remove_file(fixture.run.join("excluded-2.json")).unwrap();
            assert!(!fixture.replay().status.success());
        }
    }
}
