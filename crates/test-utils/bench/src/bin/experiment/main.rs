mod analysis;
mod game;
mod history;
mod store;

use std::env;
use std::fs;
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::result::Result as StdResult;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use chess_kit_arena::{
    DefaultOpeningSchedule, DefaultPairExecutor, OpeningSchedule, PairExecutor, ScheduledGame,
    parse_openings, write_schedule,
};
use chess_kit_bench::{BUILD, cpu_model, file_digest};
use chess_kit_primitives::SearchDepth;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use signal_hook::{
    consts::{SIGINT, SIGTERM},
    flag,
};

use crate::analysis::Analysis;
use crate::store::{load, save};

type Result<T> = StdResult<T, String>;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
enum Evaluator {
    Psqt,
    Noop,
    Process { binary: PathBuf, sha256: String },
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
    #[serde(default = "one_worker")]
    workers: usize,
    maximum_plies: usize,
    depth: i8,
    nodes: Option<NonZeroU64>,
    #[serde(default)]
    sprt: Option<analysis::SprtProfile>,
    clock_ms: Option<u64>,
    #[serde(default)]
    increment_ms: u64,
    #[serde(default)]
    max_forfeits: usize,
    openings: PathBuf,
    reserved: PathBuf,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    comparison: Option<history::Comparison>,
    schema: u32,
    profile: Profile,
    build: String,
    binary_sha256: String,
    cpu: String,
    suite_sha256: [String; 2],
}

fn one_worker() -> usize {
    1
}

fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

fn schedule(p: &Profile, suites: &[String; 2]) -> Result<Vec<ScheduledGame>> {
    if !(1..=128).contains(&p.workers) {
        return Err("workers must be in 1..=128".into());
    }
    if !(1..=4096).contains(&p.hash_mb) || 2 * p.hash_mb * p.workers > p.memory_mb {
        return Err("two positive hash tables per worker must fit the memory budget".into());
    }
    if !(1..=10_000).contains(&p.maximum_plies) {
        return Err("maximum_plies must be in 1..=10000".into());
    }

    match p.clock_ms {
        Some(1..=86_400_000)
            if p.increment_ms <= 86_400_000 && p.nodes.is_none() && p.max_forfeits <= p.games => {}
        None if p.increment_ms == 0 && p.max_forfeits == 0 => {}
        _ => return Err("invalid clock, node or forfeit policy".into()),
    }

    for kind in [&p.baseline, &p.candidate] {
        if let Evaluator::Process { binary, sha256 } = kind {
            if p.nodes.is_some() {
                return Err("UCI does not negotiate node capability".into());
            }
            if !binary.is_absolute()
                || sha256.len() != 64
                || !sha256.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err("process players require an absolute path and SHA-256".into());
            }
        }
    }
    let _ = Analysis::new(p)?;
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

fn run(profile: Profile, dir: &Path, comparison: Option<history::Comparison>) -> Result<Value> {
    let suites = [
        store::read(&profile.openings)?,
        store::read(&profile.reserved)?,
    ];
    let games = schedule(&profile, &suites)?;
    for kind in [&profile.baseline, &profile.candidate] {
        game::verify(kind)?;
    }
    let manifest = Manifest {
        comparison,
        schema: 1,
        profile,
        build: BUILD.into(),
        cpu: cpu_model()?,
        binary_sha256: file_digest(&env::current_exe().map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?,
        suite_sha256: suites.each_ref().map(|s| digest(s)),
    };

    history::validate(&manifest)?;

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
    let cancelled = Arc::new(AtomicBool::new(false));
    for signal in [SIGINT, SIGTERM] {
        flag::register(signal, cancelled.clone()).map_err(|e| e.to_string())?;
    }
    let pairs = games.chunks_exact(2).collect::<Vec<_>>();
    let report = DefaultPairExecutor::execute(
        &pairs,
        manifest.profile.workers,
        &cancelled,
        |pair| game::execute(dir, &manifest.profile, pair, &cancelled),
        |pair, result| {
            analysis.add(pair[0].pair_id, result)?;
            Ok(!analysis.stopped())
        },
        |_, _| {},
    )?;
    save(
        &dir.join("workers.json"),
        &json!({
            "consumed": report.consumed,
            "dispatched": report.dispatched,
            "excluded": report.excluded,
            "errors": report.errors,
            "cancelled": report.cancelled,
        }),
    )?;
    if report.cancelled || cancelled.load(Ordering::Acquire) || !report.errors.is_empty() {
        return history::failed(
            dir,
            "worker failure or cancellation, see workers.json".into(),
        );
    }
    for index in report.excluded {
        for game in [2 * index, 2 * index + 1] {
            fs::rename(
                dir.join(format!("game-{game}.json")),
                dir.join(format!("excluded-{game}.json")),
            )
            .map_err(|e| e.to_string())?;
        }
    }

    let summary = match summarize(dir, &analysis, &manifest.profile) {
        Ok(summary) => summary,
        Err(error) => return history::failed(dir, error),
    };
    save(&dir.join("summary.json"), &summary)?;
    let seal = store::seal(dir, analysis.games())?;
    if cancelled.load(Ordering::Acquire) {
        return Err("cancelled before completion".into());
    }
    save(&dir.join("complete.json"), &seal)?;
    Ok(summary)
}

fn summarize(dir: &Path, analysis: &Analysis, p: &Profile) -> Result<Value> {
    let mut summary = analysis.summary(p)?;
    if p.clock_ms.is_some() {
        let mut forfeits = 0;
        for index in 0..analysis.games() {
            let game: Value = load(&dir.join(format!("game-{index}.json")))?;
            forfeits += usize::from(game["flagged"] == true);
        }
        if forfeits > p.max_forfeits {
            return Err(format!(
                "{forfeits} time forfeits exceeded stability threshold"
            ));
        }
        summary["time_forfeits"] = forfeits.into();
    }
    Ok(summary)
}

fn replay(dir: &Path) -> Result<Value> {
    let manifest: Manifest = load(&dir.join("manifest.json"))?;
    history::validate(&manifest)?;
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
    let mut seal: Value = load(&dir.join("complete.json"))?;
    // Original schema-one fixed samples always ran the entire schedule.
    if p.sprt.is_none() && seal.is_object() && seal.get("games").is_none() {
        seal["games"] = games.len().into();
    }
    let played = seal["games"]
        .as_u64()
        .ok_or("missing completed game count")? as usize;
    if played == 0 || played > games.len() || !played.is_multiple_of(2) {
        return Err("invalid completed game count".into());
    }
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let name = entry.map_err(|e| e.to_string())?.file_name();
        let name = name.to_string_lossy();
        if let Some(index) = name
            .strip_prefix("game-")
            .and_then(|n| n.strip_suffix(".json"))
            && index
                .parse::<usize>()
                .map_err(|_| "invalid game filename")?
                >= played
        {
            return Err("game record beyond declared stopping point".into());
        }
    }
    if seal != store::seal(dir, played)? {
        return Err("invalid run seal".into());
    }

    let mut analysis = Analysis::new(p)?;
    for pair in games[..played].chunks_exact(2) {
        if analysis.stopped() {
            return Err("records after sequential stop".into());
        }
        let result = game::replay(dir, p, pair)?;
        analysis.add(pair[0].pair_id, result)?;
    }
    let summary = summarize(dir, &analysis, p)?;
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
        [cmd, profile, dir] if cmd == "run" => load(Path::new(profile)).and_then(|p| run(p, Path::new(dir), None)),
        [cmd, plan, dir] if cmd == "compare" => history::compare(Path::new(plan), Path::new(dir)),
        [cmd, output, runs @ ..] if cmd == "history" && !runs.is_empty() => history::report(Path::new(output), runs),
        [cmd, dir] if cmd == "replay" => replay(Path::new(dir)),
        _ => Err("usage: experiment run PROFILE RUN_DIRECTORY | compare PLAN RUN_DIRECTORY | history OUTPUT RUN... | replay RUN_DIRECTORY".into()),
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
