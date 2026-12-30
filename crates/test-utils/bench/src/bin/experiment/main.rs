mod analysis;
mod game;
mod store;

use std::env;
use std::fs;
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::result::Result as StdResult;

use chess_kit_arena::{
    DefaultOpeningSchedule, OpeningSchedule, ScheduledGame, parse_openings, write_schedule,
};
use chess_kit_bench::{BUILD, cpu_model, file_digest};
use chess_kit_primitives::SearchDepth;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::analysis::Analysis;
use crate::store::{load, save};

type Result<T> = StdResult<T, String>;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Evaluator {
    Psqt,
    Noop,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    baseline: Evaluator,
    candidate: Evaluator,
    seed: u64,
    games: usize,
    hash_mb: usize,
    memory_mb: usize,
    maximum_plies: usize,
    depth: i8,
    nodes: Option<NonZeroU64>,
    openings: PathBuf,
    reserved: PathBuf,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    profile: Profile,
    build: String,
    binary_sha256: String,
    cpu: String,
    suite_sha256: [String; 2],
}

fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

fn schedule(p: &Profile, suites: &[String; 2]) -> Result<Vec<ScheduledGame>> {
    if !(1..=4096).contains(&p.hash_mb) || 2 * p.hash_mb > p.memory_mb {
        return Err("two positive hash tables must fit the memory budget".into());
    }
    if !(1..=10_000).contains(&p.maximum_plies) {
        return Err("maximum_plies must be in 1..=10000".into());
    }

    let depth = SearchDepth::new(p.depth).map_err(|_| "invalid depth")?;
    DefaultOpeningSchedule.schedule(
        &parse_openings(&suites[0])?,
        &parse_openings(&suites[1])?,
        p.games,
        p.seed,
        depth,
    )
}

fn order(games: &[ScheduledGame]) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    write_schedule(games, &mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes)
}

fn run(profile: &Path, dir: &Path) -> Result<Value> {
    let profile: Profile = load(profile)?;
    let suites = [
        store::read(&profile.openings)?,
        store::read(&profile.reserved)?,
    ];
    let games = schedule(&profile, &suites)?;
    let manifest = Manifest {
        schema: 1,
        profile,
        build: BUILD.into(),
        cpu: cpu_model()?,
        binary_sha256: file_digest(&env::current_exe().map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?,
        suite_sha256: suites.each_ref().map(|s| digest(s)),
    };

    // Exclusive directory creation reserves the run. Only a complete seal
    // indicates success. Interrupted attempts remain available for inspection.
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::create_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    save(&dir.join("manifest.json"), &manifest)?;
    for (name, data) in ["openings.tsv", "reserved.tsv"].iter().zip(&suites) {
        store::write(&dir.join(name), data.as_bytes())?;
    }
    store::write(&dir.join("schedule.tsv"), &order(&games)?)?;

    let mut analysis = Analysis::new(&manifest.profile)?;
    for pair in games.chunks_exact(2) {
        let result = game::execute(dir, &manifest.profile, pair)?;
        analysis.add(pair[0].pair_id, result)?;
    }

    let summary = analysis.summary(&manifest.profile)?;
    save(&dir.join("summary.json"), &summary)?;
    save(&dir.join("complete.json"), &store::seal(dir, games.len())?)?;
    Ok(summary)
}

fn replay(dir: &Path) -> Result<Value> {
    let manifest: Manifest = load(&dir.join("manifest.json"))?;
    if manifest.schema != 1 {
        return Err("unsupported manifest schema".into());
    }
    let suites = [
        store::read(&dir.join("openings.tsv"))?,
        store::read(&dir.join("reserved.tsv"))?,
    ];
    if manifest.suite_sha256 != suites.each_ref().map(|s| digest(s)) {
        return Err("suite digest mismatch".into());
    }

    let p = &manifest.profile;
    let games = schedule(p, &suites)?;
    if order(&games)? != store::read(&dir.join("schedule.tsv"))?.as_bytes() {
        return Err("schedule differs from the declared experiment".into());
    }
    let seal: Value = load(&dir.join("complete.json"))?;
    if seal != store::seal(dir, games.len())? {
        return Err("invalid run seal".into());
    }

    let mut analysis = Analysis::new(p)?;
    for pair in games.chunks_exact(2) {
        let result = game::replay(dir, p, pair)?;
        analysis.add(pair[0].pair_id, result)?;
    }
    let summary = analysis.summary(p)?;
    if serde_json::to_vec(&summary).unwrap()
        != fs::read(dir.join("summary.json")).map_err(|e| e.to_string())?
    {
        return Err("replayed summary mismatch".into());
    }
    Ok(summary)
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    let result = match args.as_slice() {
        [cmd, profile, dir] if cmd == "run" => run(Path::new(profile), Path::new(dir)),
        [cmd, dir] if cmd == "replay" => replay(Path::new(dir)),
        _ => Err("usage: experiment run PROFILE RUN_DIRECTORY | replay RUN_DIRECTORY".into()),
    };
    match result {
        Ok(value) => {
            println!("{value}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("experiment invalid: {e}");
            ExitCode::FAILURE
        }
    }
}
