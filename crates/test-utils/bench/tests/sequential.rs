mod common;

use common::{Fixture, summary};
use serde_json::json;

#[test]
fn sequential_cap_replays_without_fixed_sample_interval() {
    let fixture = Fixture::new();
    fixture.configure(|p| {
        p["sprt"] = json!({"elo0":0.0,"elo1":10.0,"alpha":0.05,"beta":0.05,"maximum_pairs":1})
    });
    let result = summary(&fixture.run());
    assert_eq!(result["decision"], "inconclusive");
    assert_eq!(result["games"], 2);
    assert_eq!(result["path"].as_array().unwrap().len(), 1);
    assert!(result.get("interval95").is_none());
    assert_eq!(result, summary(&fixture.replay()));
}

#[test]
fn invalid_sequential_configuration_fails_preflight() {
    let fixture = Fixture::new();
    fixture.configure(|p| {
        p["sprt"] = json!({"elo0":10.0,"elo1":0.0,"alpha":0.05,"beta":0.05,"maximum_pairs":1})
    });
    assert!(!fixture.run().status.success());
    assert!(!fixture.run.exists());
}
