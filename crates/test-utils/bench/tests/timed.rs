mod common;

use serde_json::Value;

use common::{Fixture, summary};

#[test]
fn timed_sample_replays_and_rejects_conflicting_limits() {
    let fixture = Fixture::new();
    fixture.configure(|p| {
        p["nodes"] = Value::Null;
        p["depth"] = 1.into();
        p["clock_ms"] = 60000.into();
        p["increment_ms"] = 50.into();
    });
    let result = summary(&fixture.run());
    assert_eq!(result["time_forfeits"], 0);
    assert_eq!(result, summary(&fixture.replay()));

    let invalid = Fixture::new();
    invalid.configure(|p| p["clock_ms"] = 100.into());
    assert!(!invalid.run().status.success());
    assert!(!invalid.run.exists());
}
