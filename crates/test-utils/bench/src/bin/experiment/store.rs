use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use chess_kit_bench::file_digest;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use super::Result;

pub(super) fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

pub(super) fn load<T: DeserializeOwned>(path: &Path) -> Result<T> {
    serde_json::from_str(&read(path)?).map_err(|e| format!("{}: {e}", path.display()))
}

pub(super) fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = File::create_new(path).map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())
}

pub(super) fn save(path: &Path, value: &impl Serialize) -> Result<()> {
    write(path, &serde_json::to_vec(value).map_err(|e| e.to_string())?)
}

pub(super) fn seal(dir: &Path, games: usize) -> Result<Value> {
    let mut files = serde_json::Map::new();
    let fixed = [
        "manifest.json",
        "openings.tsv",
        "reserved.tsv",
        "schedule.tsv",
        "summary.json",
    ];
    // Original serial archives have no worker diagnostics.
    let mut diagnostics = Vec::new();
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let name = entry.map_err(|e| e.to_string())?.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("stderr-") || name.starts_with("excluded-") || name == "workers.json" {
            diagnostics.push(name.into_owned());
        }
    }
    for name in fixed
        .into_iter()
        .map(String::from)
        .chain(diagnostics)
        .chain((0..games).map(|i| format!("game-{i}.json")))
    {
        let hash = file_digest(&dir.join(&name)).map_err(|e| format!("{name}: {e}"))?;
        files.insert(name, Value::String(hash));
    }
    Ok(json!({"schema":1,"games":games,"files":files}))
}
