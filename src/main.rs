use std::env::{self, VarError};
use std::error::Error;
use std::process::exit;

use chess_kit::comm::uci::UciAdapter;
use chess_kit::engine::{DefaultEngine, EngineConfig};
use chess_kit::primitives::SearchDepth;

/// DEFAULT_UCI_SEARCH_DEPTH is the fallback depth for an unconstrained UCI search
const DEFAULT_UCI_SEARCH_DEPTH: SearchDepth = match SearchDepth::new(4) {
    Ok(depth) => depth,
    Err(_) => panic!("default UCI search depth must be positive"),
};

/// UCI_TRANSPOSITION_TABLE_SIZE_MB is the transposition table size selected by
/// the UCI presentation
const UCI_TRANSPOSITION_TABLE_SIZE_MB: usize = 1024;

fn main() {
    if let Err(error) = run() {
        eprintln!("chess-kit: {error}");
        exit(1);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    // Launchers can avoid allocating the full default table before UCI negotiation.
    let size = match env::var("CHESS_KIT_HASH_MB") {
        Ok(value) => value.parse::<usize>()?,
        Err(VarError::NotPresent) => UCI_TRANSPOSITION_TABLE_SIZE_MB,
        Err(error) => return Err(error.into()),
    };
    if !(1..=4096).contains(&size) {
        return Err("CHESS_KIT_HASH_MB must be between 1 and 4096".into());
    }

    let engine = DefaultEngine::new(EngineConfig::new(size))?;
    let mut adapter = UciAdapter::new(engine, DEFAULT_UCI_SEARCH_DEPTH);
    chess_kit::comm::uci::run(&mut adapter)?;
    Ok(())
}
