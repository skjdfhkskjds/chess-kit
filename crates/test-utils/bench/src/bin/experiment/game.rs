use std::num::NonZeroU64;
use std::path::Path;
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Duration;

use chess_kit_arena::{
    GameRecord, GameReferee, Player, PlayerReply, PlyRecord, Referee, ScheduledGame, Termination,
    play_game, replay_game,
};
use chess_kit_engine::{Engine, EngineConfig, EngineSession, PositionBase, SearchLimits};
use chess_kit_eval::{NoOpEvalState, PSQTEvalState};
use chess_kit_primitives::{Move, SearchDepth, Sides};
use chess_kit_stats::Outcome;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{Evaluator, Profile, Result, store};

struct Local<E: Engine> {
    engine: E,
    id: &'static str,
    budget: Option<NonZeroU64>,
}

impl<E: Engine> Player for Local<E> {
    /// @impl: Player::choose_timed
    fn choose_timed(
        &mut self,
        fen: &str,
        history: &[Move],
        depth: SearchDepth,
        remaining: [Duration; 2],
        increment: Duration,
    ) -> Result<PlayerReply> {
        self.engine
            .set_position(PositionBase::Fen(fen.into()), history)
            .map_err(|e| e.to_string())?;
        let mut limits = SearchLimits::depth(depth);
        limits.white_time = Some(remaining[0]);
        limits.black_time = Some(remaining[1]);
        limits.white_increment = Some(increment);
        limits.black_increment = Some(increment);
        let r = self.engine.search(&limits).map_err(|e| e.to_string())?;
        Ok(PlayerReply {
            mv: r.best_move,
            telemetry: Some(r.into()),
        })
    }

    /// @impl: Player::name
    fn name(&self) -> &str {
        self.id
    }

    /// @impl: Player::reset
    fn reset(&mut self) -> Result<()> {
        self.engine.new_game().map_err(|e| e.to_string())
    }

    /// @impl: Player::choose
    fn choose(&mut self, fen: &str, history: &[Move], depth: SearchDepth) -> Result<PlayerReply> {
        self.engine
            .set_position(PositionBase::Fen(fen.into()), history)
            .map_err(|e| e.to_string())?;
        let limits = SearchLimits::depth(depth);
        if let Some(budget) = self.budget {
            let r = self
                .engine
                .search_nodes(&limits, budget)
                .map_err(|e| e.to_string())?;
            return Ok(PlayerReply {
                mv: r.best_move,
                telemetry: Some(r),
            });
        }

        let result = self.engine.search(&limits).map_err(|e| e.to_string())?;
        Ok(PlayerReply {
            mv: result.best_move,
            telemetry: Some(result.into()),
        })
    }
}

pub(super) fn verify(kind: &Evaluator) -> Result<()> {
    if let Evaluator::Process { binary, sha256 } = kind {
        let actual = chess_kit_bench::file_digest(binary).map_err(|e| e.to_string())?;
        if actual != *sha256 {
            return Err(format!(
                "executable digest mismatch for {}",
                binary.display()
            ));
        }
    }
    Ok(())
}

fn player(
    p: &Profile,
    kind: &Evaluator,
    id: &'static str,
    log: &Path,
    cancel: &Arc<AtomicBool>,
) -> Result<Box<dyn Player>> {
    let config = EngineConfig::new(p.hash_mb);
    let budget = p.nodes;
    match kind {
        Evaluator::Process { binary, .. } => {
            verify(kind)?;
            Ok(Box::new(chess_kit_arena::UciPlayer::new(
                binary,
                p.hash_mb,
                id,
                cancel.clone(),
                log,
                Duration::from_secs(30),
            )?))
        }
        Evaluator::Psqt => Ok(Box::new(Local {
            engine: EngineSession::<PSQTEvalState>::new(config).map_err(|e| e.to_string())?,
            id,
            budget,
        })),
        Evaluator::Noop => Ok(Box::new(Local {
            engine: EngineSession::<NoOpEvalState>::new(config).map_err(|e| e.to_string())?,
            id,
            budget,
        })),
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Measurement {
    nodes: u64,
    elapsed_ns: u128,
    depth: Option<i8>,
    score: Option<i32>,
}

impl From<&chess_kit_engine::NodeSearchOutcome> for Measurement {
    /// @impl: From::from
    fn from(search: &chess_kit_engine::NodeSearchOutcome) -> Self {
        Self {
            nodes: search.nodes,
            elapsed_ns: search.elapsed.as_nanos(),
            depth: search.completed.as_ref().map(|s| s.depth.get()),
            score: search.completed.as_ref().map(|s| s.score),
        }
    }
}

fn color(side: Sides) -> &'static str {
    match side {
        Sides::White => "white",
        Sides::Black => "black",
    }
}

fn termination(reason: Termination) -> &'static str {
    match reason {
        Termination::Checkmate => "checkmate",
        Termination::Stalemate => "stalemate",
        Termination::Repetition => "repetition",
        Termination::FiftyMoveRule => "fifty_move_rule",
        Termination::DeadMaterial => "dead_material",
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGame {
    #[serde(default)]
    clocks: Vec<([u64; 2], u64)>,
    #[serde(default)]
    flagged: bool,
    pair_id: u64,
    candidate_white: bool,
    opening_id: String,
    players: [String; 2],
    moves: Vec<String>,
    measurements: Vec<Option<Measurement>>,
    termination: String,
    winner: Option<String>,
}

impl RawGame {
    fn record(game: &ScheduledGame, record: &GameRecord) -> Self {
        Self {
            clocks: Vec::new(),
            flagged: false,
            pair_id: game.pair_id,
            candidate_white: game.candidate_white,
            opening_id: game.opening.id.clone(),
            players: record.players.clone(),
            moves: record.plies.iter().map(|ply| ply.mv.to_string()).collect(),
            measurements: record
                .plies
                .iter()
                .map(|ply| ply.telemetry.as_ref().map(Measurement::from))
                .collect(),
            termination: record
                .termination
                .map(termination)
                .unwrap_or("invalid")
                .into(),
            winner: record.winner.map(|side| color(side).into()),
        }
    }

    fn validate(&self, p: &Profile, game: &ScheduledGame) -> Result<Outcome> {
        let players = if game.candidate_white {
            ["candidate", "baseline"]
        } else {
            ["baseline", "candidate"]
        };
        if self.pair_id != game.pair_id
            || self.candidate_white != game.candidate_white
            || self.opening_id != game.opening.id
            || self.players != players
            || self.measurements.len() != self.moves.len()
            || self.moves.len() > p.maximum_plies
        {
            return Err("record differs from schedule".into());
        }

        let mut referee = Referee::from_fen(&game.opening.fen, &game.opening.moves)?;
        let mut plies = Vec::new();
        for text in &self.moves {
            let mv = referee
                .legal_moves()
                .as_slice()
                .iter()
                .find(|mv| mv.to_string() == *text)
                .copied()
                .ok_or("illegal recorded move")?;
            referee.play(mv)?;
            plies.push(PlyRecord {
                mv,
                telemetry: None,
            });
        }

        let winner = match self.winner.as_deref() {
            Some("white") => Some(Sides::White),
            Some("black") => Some(Sides::Black),
            None => None,
            _ => return Err("unknown winner".into()),
        };
        if let Some(initial) = p.clock_ms {
            let mut r = Referee::from_fen(&game.opening.fen, &game.opening.moves)?;
            let mut evidence = Vec::new();
            for (i, (before, elapsed)) in self.clocks.iter().enumerate() {
                let mv = plies.get(i).map(|p| p.mv);
                evidence.push(chess_kit_arena::ClockEvidence {
                    side: r.turn(),
                    before: before.map(Duration::from_nanos),
                    elapsed: Duration::from_nanos(*elapsed),
                    reply: PlayerReply {
                        mv,
                        telemetry: None,
                    },
                });
                if let Some(mv) = mv {
                    r.play(mv)?;
                }
            }
            let reason = referee.termination();
            let expected = if self.flagged {
                "time_forfeit"
            } else {
                reason.map(termination).ok_or("incomplete game")?
            };
            if self.termination != expected {
                return Err("termination mismatch".into());
            }
            let timed = chess_kit_arena::TimedGame {
                control: chess_kit_arena::ClockControl {
                    initial: Duration::from_millis(initial),
                    increment: Duration::from_millis(p.increment_ms),
                },
                record: GameRecord {
                    players: self.players.clone(),
                    fen: game.opening.fen.clone(),
                    opening: game.opening.moves.clone(),
                    depth: game.depth,
                    plies,
                    termination: reason,
                    winner: if self.flagged { None } else { winner },
                },
                clocks: evidence,
                flagged: self.flagged.then_some(r.turn()),
                winner,
            };
            chess_kit_arena::replay_timed(&timed)?;
            return Ok(outcome(winner, game.candidate_white));
        } else if self.flagged || !self.clocks.is_empty() {
            return Err("unexpected clocks".into());
        }
        let reason = referee.termination().ok_or("incomplete game")?;
        if self.termination != termination(reason) {
            return Err("recorded game result differs from replay".into());
        }

        replay_game(&GameRecord {
            players: self.players.clone(),
            fen: game.opening.fen.clone(),
            opening: game.opening.moves.clone(),
            depth: game.depth,
            plies,
            termination: Some(reason),
            winner,
        })?;
        Ok(outcome(winner, game.candidate_white))
    }
}

fn outcome(winner: Option<Sides>, candidate_white: bool) -> Outcome {
    match winner {
        None => Outcome::Draw,
        Some(color) if (color == Sides::White) == candidate_white => Outcome::Win,
        Some(_) => Outcome::Loss,
    }
}

fn play(
    p: &Profile,
    game: &ScheduledGame,
    dir: &Path,
    cancel: &Arc<AtomicBool>,
) -> Result<RawGame> {
    let log = |id| {
        dir.join(format!(
            "stderr-{}-{}-{id}.log",
            game.pair_id, game.candidate_white
        ))
    };
    let mut baseline = player(p, &p.baseline, "baseline", &log("baseline"), cancel)?;
    let mut candidate = player(p, &p.candidate, "candidate", &log("candidate"), cancel)?;
    let (white, black) = if game.candidate_white {
        (&mut candidate, &mut baseline)
    } else {
        (&mut baseline, &mut candidate)
    };
    let result = play_session(p, game, dir, white.as_mut(), black.as_mut());
    let diagnostics = baseline.finish().and(candidate.finish());
    let record = result?;
    diagnostics?;
    Ok(record)
}

fn play_session(
    p: &Profile,
    game: &ScheduledGame,
    dir: &Path,
    white: &mut dyn Player,
    black: &mut dyn Player,
) -> Result<RawGame> {
    if let Some(initial) = p.clock_ms {
        let timed = chess_kit_arena::play_timed(
            white,
            black,
            &game.opening.fen,
            &game.opening.moves,
            game.depth,
            p.maximum_plies,
            chess_kit_arena::ClockControl {
                initial: Duration::from_millis(initial),
                increment: Duration::from_millis(p.increment_ms),
            },
        )
        .or_else(|failure| {
            write_failure(dir, game, &failure)?;
            Err(failure.reason)
        })?;
        chess_kit_arena::replay_timed(&timed)?;
        let mut raw = RawGame::record(game, &timed.record);
        raw.clocks = timed
            .clocks
            .iter()
            .map(|c| {
                (
                    c.before.map(|d| d.as_nanos() as u64),
                    c.elapsed.as_nanos() as u64,
                )
            })
            .collect();
        raw.flagged = timed.flagged.is_some();
        raw.winner = timed.winner.map(|c| color(c).into());
        if raw.flagged {
            raw.termination = "time_forfeit".into();
        }
        return Ok(raw);
    }
    match play_game(
        white,
        black,
        &game.opening.fen,
        &game.opening.moves,
        game.depth,
        p.maximum_plies,
    ) {
        Ok(record) => {
            replay_game(&record)?;
            Ok(RawGame::record(game, &record))
        }
        Err(failure) => {
            write_failure(dir, game, &failure)?;
            Err(failure.reason)
        }
    }
}

fn write_failure(
    dir: &Path,
    game: &ScheduledGame,
    failure: &chess_kit_arena::GameFailure,
) -> Result<()> {
    store::save(
        &dir.join(format!("failure-{}.json", game.pair_id)),
        &json!({
            "reason":failure.reason,"side":failure.side.map(color),
            "attempted":failure.attempted.as_ref().map(|reply| json!({
                "move": reply.mv.map(|mv| mv.to_string()),
                "measurements": reply.telemetry.as_ref().map(Measurement::from)
            })),"partial":RawGame::record(game,&failure.record)
        }),
    )?;
    Ok(())
}

fn process(
    dir: &Path,
    p: &Profile,
    pair: &[ScheduledGame],
    live: Option<&Arc<AtomicBool>>,
) -> Result<[Outcome; 2]> {
    let mut outcomes = [None; 2];
    for (offset, game) in pair.iter().enumerate() {
        let path = dir.join(format!("game-{}.json", game.pair_id * 2 + offset as u64));
        let raw = if let Some(cancel) = live {
            let game_record = play(p, game, dir, cancel)?;
            verify(&p.baseline)?;
            verify(&p.candidate)?;
            store::save(&path, &game_record)?;
            game_record
        } else {
            store::load(&path)?
        };
        let slot = &mut outcomes[usize::from(!game.candidate_white)];
        if slot.replace(raw.validate(p, game)?).is_some() {
            return Err("duplicate candidate color".into());
        }
    }
    let [Some(white), Some(black)] = outcomes else {
        return Err("incomplete pair".into());
    };
    Ok([white, black])
}

pub(super) fn execute(
    dir: &Path,
    p: &Profile,
    pair: &[ScheduledGame],
    cancel: &Arc<AtomicBool>,
) -> Result<[Outcome; 2]> {
    process(dir, p, pair, Some(cancel))
}

pub(super) fn replay(dir: &Path, p: &Profile, pair: &[ScheduledGame]) -> Result<[Outcome; 2]> {
    process(dir, p, pair, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asymmetric_results_follow_the_candidate_across_colors() {
        for (white, black, expected) in [
            (Sides::White, Sides::Black, Outcome::Win),
            (Sides::Black, Sides::White, Outcome::Loss),
        ] {
            assert_eq!(outcome(Some(white), true), expected);
            assert_eq!(outcome(Some(black), false), expected);
        }
        assert_eq!(outcome(None, false), Outcome::Draw);
    }
}
