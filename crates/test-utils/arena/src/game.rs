use std::time::Duration;

use chess_kit_engine::{Engine, NodeSearchOutcome, PositionBase, SearchLimits};
use chess_kit_primitives::{Move, SearchDepth, Sides};

use crate::{GameReferee, Player, Referee, Termination};

/// `EnginePlayer` adapts a synchronous engine session.
pub struct EnginePlayer<E: Engine>(pub E);

impl<E: Engine> Player for EnginePlayer<E> {
    /// @impl: Player::choose_timed
    fn choose_timed(
        &mut self,
        fen: &str,
        history: &[Move],
        depth: SearchDepth,
        remaining: [Duration; 2],
        increment: Duration,
    ) -> Result<PlayerReply, String> {
        self.0
            .set_position(PositionBase::Fen(fen.into()), history)
            .map_err(|e| e.to_string())?;
        let mut limits = SearchLimits::depth(depth);
        limits.white_time = Some(remaining[0]);
        limits.black_time = Some(remaining[1]);
        limits.white_increment = Some(increment);
        limits.black_increment = Some(increment);
        let result = self.0.search(&limits).map_err(|e| e.to_string())?;
        Ok(PlayerReply {
            mv: result.best_move,
            telemetry: Some(result.into()),
        })
    }

    /// @impl: Player::name
    fn name(&self) -> &str {
        self.0.name()
    }

    /// @impl: Player::reset
    fn reset(&mut self) -> Result<(), String> {
        self.0.new_game().map_err(|e| e.to_string())
    }

    /// @impl: Player::choose
    fn choose(
        &mut self,
        fen: &str,
        history: &[Move],
        depth: SearchDepth,
    ) -> Result<PlayerReply, String> {
        self.0
            .set_position(PositionBase::Fen(fen.into()), history)
            .map_err(|e| e.to_string())?;
        let result = self
            .0
            .search(&SearchLimits::depth(depth))
            .map_err(|e| e.to_string())?;
        Ok(PlayerReply {
            mv: result.best_move,
            telemetry: Some(result.into()),
        })
    }
}

/// `PlayerReply` permits players without search instrumentation.
///
/// @type
#[derive(Clone, Debug)]
pub struct PlayerReply {
    pub mv: Option<Move>,
    pub telemetry: Option<NodeSearchOutcome>,
}

/// `PlyRecord` records the canonical move and optional measurements.
///
/// @type
#[derive(Clone, Debug)]
pub struct PlyRecord {
    pub mv: Move,
    pub telemetry: Option<NodeSearchOutcome>,
}

/// `GameRecord` retains everything necessary to replay a completed game.
///
/// @type
#[derive(Clone, Debug)]
pub struct GameRecord {
    pub players: [String; 2],
    pub fen: String,
    pub opening: Vec<Move>,
    pub depth: SearchDepth,
    pub plies: Vec<PlyRecord>,
    pub termination: Option<Termination>,
    pub winner: Option<Sides>,
}

/// `GameFailure` preserves the partial record without assigning a result.
///
/// @type
#[derive(Clone, Debug)]
pub struct GameFailure {
    pub reason: String,
    pub side: Option<Sides>,
    pub attempted: Option<PlayerReply>,
    pub record: Box<GameRecord>,
}

/// `play_game` resets both players and validates every reply independently.
///
/// @param: white - isolated White session
/// @param: black - isolated Black session
/// @param: fen - initial board
/// @param: opening - canonical moves before play
/// @param: depth - positive per-move search depth
/// @param: maximum_plies - safety bound excluding the opening
/// @return: completed game or an unscored partial record
/// @side-effects: resets and advances both players
pub fn play_game(
    white: &mut dyn Player,
    black: &mut dyn Player,
    fen: &str,
    opening: &[Move],
    depth: SearchDepth,
    maximum_plies: usize,
) -> Result<GameRecord, GameFailure> {
    let mut record = GameRecord {
        players: [white.name().into(), black.name().into()],
        fen: fen.into(),
        opening: opening.into(),
        depth,
        plies: Vec::new(),
        termination: None,
        winner: None,
    };
    let mut failed_side = None;
    let mut attempted = None;
    let mut run = |record: &mut GameRecord| -> Result<(), String> {
        let mut referee = Referee::from_fen(fen, opening)?;
        failed_side = Some(Sides::White);
        white.reset()?;
        failed_side = Some(Sides::Black);
        black.reset()?;
        failed_side = None;

        loop {
            let side = referee.turn();
            if let Some(reason) = referee.termination() {
                record.termination = Some(reason);
                if reason == Termination::Checkmate {
                    record.winner = Some(if side == Sides::White {
                        Sides::Black
                    } else {
                        Sides::White
                    });
                }
                return Ok(());
            }
            if record.plies.len() >= maximum_plies {
                return Err("game ply budget exhausted".into());
            }
            let player: &mut dyn Player = if side == Sides::White {
                &mut *white
            } else {
                &mut *black
            };
            failed_side = Some(side);
            let reply = player.choose(fen, referee.moves(), depth)?;
            attempted = Some(reply.clone());
            let mv = reply.mv.ok_or("player returned no move in live position")?;
            referee.play(mv)?;
            attempted = None;
            failed_side = None;
            record.plies.push(PlyRecord {
                mv,
                telemetry: reply.telemetry,
            });
        }
    };
    match run(&mut record) {
        Ok(()) => Ok(record),
        Err(reason) => Err(GameFailure {
            reason,
            side: failed_side,
            attempted,
            record: Box::new(record),
        }),
    }
}

/// `replay_game` verifies the recorded terminal reason and winning color.
///
/// @param: record - completed game to verify
/// @return: error on illegal moves or an inconsistent result
pub fn replay_game(record: &GameRecord) -> Result<(), String> {
    let mut referee = Referee::from_fen(&record.fen, &record.opening)?;
    for ply in &record.plies {
        referee.play(ply.mv)?;
    }
    if referee.termination() != record.termination || record.termination.is_none() {
        return Err("recorded termination mismatch".into());
    }
    let winner = if record.termination == Some(Termination::Checkmate) {
        Some(if referee.turn() == Sides::White {
            Sides::Black
        } else {
            Sides::White
        })
    } else {
        None
    };
    if winner != record.winner {
        return Err("recorded winner mismatch".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Script {
        resets: usize,
        mv: Option<Move>,
    }

    impl Player for Script {
        /// @impl: Player::name
        fn name(&self) -> &str {
            "script"
        }

        /// @impl: Player::reset
        fn reset(&mut self) -> Result<(), String> {
            self.resets += 1;
            Ok(())
        }

        fn choose(&mut self, _: &str, _: &[Move], _: SearchDepth) -> Result<PlayerReply, String> {
            Ok(PlayerReply {
                mv: self.mv,
                telemetry: None,
            })
        }
    }

    #[test]
    fn terminal_games_reset_players_and_replay_without_search() {
        let mut white = Script {
            resets: 0,
            mv: None,
        };
        let mut black = Script {
            resets: 0,
            mv: None,
        };
        let result = play_game(
            &mut white,
            &mut black,
            "7k/6Q1/5K2/8/8/8/8/8 b - - 100 1",
            &[],
            SearchDepth::new(1).unwrap(),
            10,
        )
        .unwrap();
        assert_eq!(result.winner, Some(Sides::White));
        assert_eq!((white.resets, black.resets), (1, 1));
        replay_game(&result).unwrap();
    }

    #[test]
    fn missing_replies_invalidate_the_record() {
        let mut white = Script {
            resets: 0,
            mv: None,
        };
        let mut black = Script {
            resets: 0,
            mv: None,
        };
        let failure = play_game(
            &mut white,
            &mut black,
            "4k3/8/8/8/8/8/8/R3K3 w - - 0 1",
            &[],
            SearchDepth::new(1).unwrap(),
            10,
        )
        .unwrap_err();
        assert!(failure.reason.contains("no move"));
        assert_eq!(failure.record.termination, None);
    }
}

#[cfg(test)]
mod integration_tests {
    use std::time::Duration;

    use chess_kit_engine::{DefaultEngine, EngineConfig};
    use chess_kit_primitives::Square;

    use super::*;

    struct Reply(Result<Option<Move>, String>);

    impl Player for Reply {
        /// @impl: Player::name
        fn name(&self) -> &str {
            "reply"
        }

        /// @impl: Player::reset
        fn reset(&mut self) -> Result<(), String> {
            Ok(())
        }

        fn choose(&mut self, _: &str, _: &[Move], _: SearchDepth) -> Result<PlayerReply, String> {
            self.0.clone().map(|mv| PlayerReply {
                mv,
                telemetry: None,
            })
        }
    }

    #[test]
    fn scripted_mate_and_draw_replay() {
        let depth = SearchDepth::new(1).unwrap();
        let mut white = Reply(Ok(Some(Move::new(Square::G6, Square::G7))));
        let mut black = Reply(Err("should never search terminal board".into()));
        let record = play_game(
            &mut white,
            &mut black,
            "7k/8/5KQ1/8/8/8/8/8 w - - 0 1",
            &[],
            depth,
            2,
        )
        .unwrap();
        assert_eq!(record.termination, Some(Termination::Checkmate));
        replay_game(&record).unwrap();
        let draw = play_game(
            &mut white,
            &mut black,
            "4k3/8/8/8/8/8/8/4K3 w - - 0 1",
            &[],
            depth,
            2,
        )
        .unwrap();
        assert_eq!(draw.termination, Some(Termination::DeadMaterial));
        replay_game(&draw).unwrap();
    }

    #[test]
    fn illegal_and_failed_players_preserve_unscored_diagnostics() {
        for result in [Ok(Some(Move::default())), Err("broken engine".into())] {
            let mut white = Reply(result);
            let mut black = Reply(Ok(None));
            let failed = play_game(
                &mut white,
                &mut black,
                "4k3/8/8/8/8/8/8/R3K3 w - - 0 1",
                &[],
                SearchDepth::new(1).unwrap(),
                2,
            )
            .unwrap_err();
            assert!(!failed.reason.is_empty());
            assert!(failed.record.plies.is_empty());
            assert_eq!(failed.side, Some(Sides::White));
            assert_eq!(failed.attempted.is_some(), failed.reason == "illegal move");
            assert_eq!(failed.record.winner, None);
            assert_eq!(failed.record.termination, None);
        }
    }

    #[test]
    fn long_setup_is_owned_by_engine() {
        let fen = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
        let mut referee = Referee::from_fen(fen, &[]).unwrap();
        let mut seed = 42u64;
        for _ in 0..260 {
            let legal = referee.legal_moves();
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            referee
                .play(legal.as_slice()[(seed >> 32) as usize % legal.as_slice().len()])
                .unwrap();
        }
        let mut player = EnginePlayer(DefaultEngine::new(EngineConfig::new(1)).unwrap());
        player
            .choose(fen, referee.moves(), SearchDepth::new(2).unwrap())
            .unwrap();
    }

    #[test]
    fn real_psqt_sessions_finish_and_swap_without_state_leaks() {
        let mut a = EnginePlayer(DefaultEngine::new(EngineConfig::new(1)).unwrap());
        let mut b = EnginePlayer(DefaultEngine::new(EngineConfig::new(1)).unwrap());
        let fen = "7k/8/5KQ1/8/8/8/8/8 w - - 0 1";
        let depth = SearchDepth::new(2).unwrap();
        let first = play_game(&mut a, &mut b, fen, &[], depth, 20).unwrap();
        let second = play_game(&mut b, &mut a, fen, &[], depth, 20).unwrap();
        assert_eq!(first.termination, Some(Termination::Checkmate));
        assert_eq!(
            first.plies.iter().map(|p| p.mv).collect::<Vec<_>>(),
            second.plies.iter().map(|p| p.mv).collect::<Vec<_>>()
        );
        assert!(first.plies.iter().all(|p| p.telemetry.is_some()));
        replay_game(&first).unwrap();
        replay_game(&second).unwrap();
    }
}
