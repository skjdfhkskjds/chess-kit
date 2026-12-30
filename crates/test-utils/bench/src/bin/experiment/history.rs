use std::collections::BTreeSet;
use std::fs;
use std::mem;
use std::path::{Path, PathBuf};

use chess_kit_bench::{Baseline, file_digest, verify};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Evaluator, Manifest, Profile, Result, replay, run, store};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    profile: PathBuf,
    anchor: PathBuf,
    candidate: PathBuf,
    anchor_manifest_sha256: String,
    candidate_manifest_sha256: String,
    cpu: String,
    holdout_sha256: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Comparison {
    plan: Plan,
    anchor: Baseline,
    candidate: Baseline,
}

fn seat(directory: &Path, registration: &Baseline) -> Evaluator {
    Evaluator::Process {
        binary: directory.join(&registration.sha256),
        sha256: registration.sha256.clone(),
    }
}

pub(super) fn compare(plan: &Path, dir: &Path) -> Result<Value> {
    let mut plan: Plan = store::load(plan)?;
    let mut profile: Profile = store::load(&plan.profile)?;
    for path in [&mut plan.anchor, &mut plan.candidate] {
        *path = path.canonicalize().map_err(|e| e.to_string())?;
    }
    let anchor = verify(&plan.anchor).map_err(|e| e.to_string())?;
    let candidate = verify(&plan.candidate).map_err(|e| e.to_string())?;
    profile.baseline = seat(&plan.anchor, &anchor);
    profile.candidate = seat(&plan.candidate, &candidate);
    // Release runs play the reserved suite and check it against development.
    mem::swap(&mut profile.openings, &mut profile.reserved);
    run(
        profile,
        dir,
        Some(Comparison {
            plan,
            anchor,
            candidate,
        }),
    )
}

pub(super) fn validate(manifest: &Manifest) -> Result<()> {
    let Some(comparison) = &manifest.comparison else {
        return Ok(());
    };
    let p = &manifest.profile;
    let plan = &comparison.plan;
    if p.sprt.is_some()
        || p.clock_ms.is_none()
        || plan.cpu != manifest.cpu
        || manifest.suite_sha256[0] != plan.holdout_sha256
    {
        return Err("comparison requires the declared CPU, holdout and fixed timed sample".into());
    }
    for (path, frozen, player, digest) in [
        (
            &plan.anchor,
            &comparison.anchor,
            &p.baseline,
            &plan.anchor_manifest_sha256,
        ),
        (
            &plan.candidate,
            &comparison.candidate,
            &p.candidate,
            &plan.candidate_manifest_sha256,
        ),
    ] {
        if file_digest(&path.join("baseline.json")).map_err(|e| e.to_string())? != *digest
            || verify(path).map_err(|e| e.to_string())? != *frozen
            || seat(path, frozen) != *player
        {
            return Err("registry entry differs from frozen comparison".into());
        }
    }
    Ok(())
}

fn settings(m: &Manifest) -> Result<Value> {
    let mut profile = serde_json::to_value(&m.profile).map_err(|e| e.to_string())?;
    for key in ["candidate", "baseline", "openings", "reserved"] {
        profile
            .as_object_mut()
            .ok_or("invalid profile")?
            .remove(key);
    }
    Ok(json!({"profile":profile,"cpu":m.cpu,"suites":m.suite_sha256}))
}

fn cell(s: &str) -> String {
    s.replace('|', "\\|").replace(['\r', '\n'], " ")
}

pub(super) fn failed(dir: &Path, reason: String) -> Result<Value> {
    let hash = file_digest(&dir.join("manifest.json")).map_err(|e| e.to_string())?;
    store::save(
        &dir.join("failed.json"),
        &json!({"manifest_sha256": hash, "reason": reason}),
    )?;
    Err(reason)
}

fn label(b: &Baseline) -> String {
    format!("{} (`{}`)", cell(&b.revision), &b.sha256[..12])
}

pub(super) fn report(output: &Path, runs: &[String]) -> Result<Value> {
    let mut seen = BTreeSet::new();
    let mut rows = Vec::new();
    let mut conditions = None;
    let mut markdown = String::from(
        "| Candidate | Anchor | Relative Elo | 95% interval | W/D/L | Flags | Failures | Raw games |\n|---|---|---|---|---|---|---|---|\n",
    );
    for name in runs {
        let dir = Path::new(name).canonicalize().map_err(|e| e.to_string())?;
        if !seen.insert(dir.clone()) {
            return Err("duplicate run directory".into());
        }
        let manifest: Manifest = store::load(&dir.join("manifest.json"))?;
        let comparison = manifest
            .comparison
            .as_ref()
            .ok_or("expected a release comparison")?;
        let current = settings(&manifest)?;
        if conditions.as_ref().is_some_and(|v| *v != current) {
            return Err("incompatible history conditions".into());
        }
        conditions = Some(current);
        validate(&manifest)?;
        let anchor = &comparison.anchor;
        let candidate = &comparison.candidate;
        let link = dir
            .to_string_lossy()
            .replace('%', "%25")
            .replace(' ', "%20")
            .replace('#', "%23");
        if dir.join("failed.json").exists() {
            let failure: Value = store::load(&dir.join("failed.json"))?;
            let hash = file_digest(&dir.join("manifest.json")).map_err(|e| e.to_string())?;
            if dir.join("complete.json").exists()
                || failure["manifest_sha256"] != hash
                || !failure["reason"].is_string()
            {
                return Err("invalid failure archive".into());
            }
            markdown.push_str(&format!(
                "| {} | {} | — | — | — | — | 1 | [diagnostics](<file://{link}/>) |\n",
                label(candidate),
                label(anchor)
            ));
            rows.push(json!({
                "candidate": candidate, "anchor": anchor, "run": dir,
                "failures": 1, "error": failure["reason"]
            }));
            continue;
        }

        let summary = replay(&dir)?;
        markdown.push_str(&format!(
            "| {} | {} | {} | {} | {}/{}/{} | {} | 0 | [games](<file://{link}/>) |\n",
            label(candidate),
            label(anchor),
            summary["elo"],
            summary["interval95"],
            summary["wins"],
            summary["draws"],
            summary["losses"],
            summary["time_forfeits"]
        ));
        rows.push(json!({
            "candidate": candidate, "anchor": anchor, "run": dir,
            "failures": 0, "summary": summary
        }));
    }
    let report = json!({"schema":1, "conditions": conditions, "comparisons": rows});
    fs::create_dir(output).map_err(|e| e.to_string())?;
    store::save(&output.join("history.json"), &report)?;
    store::write(&output.join("history.md"), markdown.as_bytes())?;
    Ok(report)
}
