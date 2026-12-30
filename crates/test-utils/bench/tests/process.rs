#[allow(dead_code)]
mod common;

use serde_json::json;

use common::Fixture;

#[test]
fn process_preflight_rejects_mismatched_digest_and_nodes() {
    for nodes in [None, Some(1)] {
        let sample = Fixture::new();
        sample.configure(|p| {
            p["candidate"] = json!({"process":{
                "binary":env!("CARGO_BIN_EXE_experiment"),
                "sha256":"0".repeat(64)
            }});
            p["nodes"] = json!(nodes);
        });
        let result = sample.run();
        assert!(!result.status.success());
        let reason = String::from_utf8_lossy(&result.stderr);
        let expected = if nodes.is_some() {
            "node capability"
        } else {
            "digest mismatch"
        };
        assert!(reason.contains(expected), "{reason}");
        assert!(!sample.run.exists());
    }
}
