use std::cell::RefCell;
use std::time::{Duration, Instant};

use chess_kit_primitives::{Move, SearchDepth, Sides};

use crate::{
    GameFailure, GameRecord, GameReferee, MatchClock, Player, PlayerReply, Referee, play_game,
    replay_game,
};

/// `ClockControl` specifies sudden death with increment.
///
/// @type
#[derive(Clone, Copy, Debug)]
pub struct ClockControl {
    pub initial: Duration,
    pub increment: Duration,
}

/// `SystemClock` measures elapsed wall time.
///
/// @type
pub struct SystemClock(Instant);

impl Default for SystemClock {
    /// @impl: Default::default
    fn default() -> Self {
        Self(Instant::now())
    }
}

impl MatchClock for SystemClock {
    /// @impl: MatchClock::now
    fn now(&mut self) -> Duration {
        self.0.elapsed()
    }
}

/// `ClockEvidence` retains every successful response, including the flagging one.
///
/// @type
#[derive(Clone, Debug)]
pub struct ClockEvidence {
    pub side: Sides,
    pub before: [Duration; 2],
    pub elapsed: Duration,
    pub reply: PlayerReply,
}

/// `TimedGame` retains normal game records and optional flag evidence.
///
/// @type
#[derive(Clone, Debug)]
pub struct TimedGame {
    pub control: ClockControl,
    pub record: GameRecord,
    pub clocks: Vec<ClockEvidence>,
    pub flagged: Option<Sides>,
    pub winner: Option<Sides>,
}

struct State<'a> {
    clock: &'a mut dyn MatchClock,
    remaining: [Duration; 2],
    control: ClockControl,
    evidence: Vec<ClockEvidence>,
    flagged: Option<Sides>,
}

struct TimedPlayer<'a, 'b> {
    player: &'a mut dyn Player,
    side: Sides,
    state: &'a RefCell<State<'b>>,
}

impl Player for TimedPlayer<'_, '_> {
    /// @impl: Player::name
    fn name(&self) -> &str {
        self.player.name()
    }

    /// @impl: Player::reset
    fn reset(&mut self) -> Result<(), String> {
        self.player.reset()
    }

    /// @impl: Player::choose
    fn choose(
        &mut self,
        fen: &str,
        history: &[Move],
        depth: SearchDepth,
    ) -> Result<PlayerReply, String> {
        let mut state = self.state.borrow_mut();
        let started = state.clock.now();
        let response = self.player.choose_timed(
            fen,
            history,
            depth,
            state.remaining,
            state.control.increment,
        );
        let elapsed = state
            .clock
            .now()
            .checked_sub(started)
            .ok_or("clock moved backwards")?;
        let reply = response?;
        let before = state.remaining;
        state.evidence.push(ClockEvidence {
            side: self.side,
            before,
            elapsed,
            reply: reply.clone(),
        });
        let index = usize::from(self.side == Sides::Black);
        if elapsed >= before[index] {
            state.flagged = Some(self.side);
            return Err("clock expired".into());
        }
        state.remaining[index] = before[index]
            .checked_sub(elapsed)
            .and_then(|d| d.checked_add(state.control.increment))
            .ok_or("clock overflow")?;
        Ok(reply)
    }
}

/// `play_timed` charges setup and search wall time when the synchronous call returns.
///
/// @param: white - White player
/// @param: black - Black player
/// @param: fen - starting board
/// @param: opening - legal prefix
/// @param: depth - search cap
/// @param: maximum_plies - safety cap
/// @param: control - starting clocks and increment
/// @return: adjudicated game or unscored failure
/// @side-effects: resets and advances both players
pub fn play_timed(
    white: &mut dyn Player,
    black: &mut dyn Player,
    fen: &str,
    opening: &[Move],
    depth: SearchDepth,
    maximum_plies: usize,
    control: ClockControl,
) -> Result<TimedGame, GameFailure> {
    play_timed_with_clock(
        (white, black),
        fen,
        opening,
        depth,
        maximum_plies,
        control,
        &mut SystemClock::default(),
    )
}

/// `play_timed_with_clock` shares the ordinary game loop with measured players.
///
/// @param: players - White and Black, in that order
/// @param: fen - starting board
/// @param: opening - legal prefix
/// @param: depth - search cap
/// @param: maximum_plies - safety cap
/// @param: control - starting clocks and increment
/// @param: clock - monotonic clock source
/// @return: adjudicated game or unscored failure
/// @side-effects: resets and advances both players
pub fn play_timed_with_clock(
    players: (&mut dyn Player, &mut dyn Player),
    fen: &str,
    opening: &[Move],
    depth: SearchDepth,
    maximum_plies: usize,
    control: ClockControl,
    clock: &mut dyn MatchClock,
) -> Result<TimedGame, GameFailure> {
    let (white, black) = players;
    let state = RefCell::new(State {
        clock,
        remaining: [control.initial; 2],
        control,
        evidence: Vec::new(),
        flagged: None,
    });
    let result = play_game(
        &mut TimedPlayer {
            player: white,
            side: Sides::White,
            state: &state,
        },
        &mut TimedPlayer {
            player: black,
            side: Sides::Black,
            state: &state,
        },
        fen,
        opening,
        depth,
        maximum_plies,
    );
    let state = state.into_inner();
    match result {
        Ok(record) => Ok(TimedGame {
            winner: record.winner,
            record,
            control,
            clocks: state.evidence,
            flagged: None,
        }),
        Err(failure) if state.flagged.is_some() => {
            let mut referee = Referee::from_fen(fen, opening).map_err(|_| failure.clone())?;
            for ply in &failure.record.plies {
                referee.play(ply.mv).map_err(|_| failure.clone())?;
            }
            let opponent = if state.flagged == Some(Sides::White) {
                Sides::Black
            } else {
                Sides::White
            };
            Ok(TimedGame {
                record: *failure.record,
                control,
                clocks: state.evidence,
                flagged: state.flagged,
                winner: referee.can_mate(opponent).then_some(opponent),
            })
        }
        Err(failure) => Err(failure),
    }
}

/// `replay_timed` checks all clock debits before replaying completed moves.
///
/// @param: game - game and recorded clock observations
/// @return: success or the first replay mismatch
pub fn replay_timed(game: &TimedGame) -> Result<(), String> {
    let mut referee = Referee::from_fen(&game.record.fen, &game.record.opening)?;
    let mut remaining = [game.control.initial; 2];
    if game.clocks.len() != game.record.plies.len() + usize::from(game.flagged.is_some()) {
        return Err("clock evidence count mismatch".into());
    }
    for (i, c) in game.clocks.iter().enumerate() {
        let index = usize::from(referee.turn() == Sides::Black);
        if c.side != referee.turn() || c.before != remaining || referee.termination().is_some() {
            return Err("clock evidence mismatch".into());
        }
        if i == game.record.plies.len() {
            if game.flagged != Some(c.side) || c.elapsed < remaining[index] {
                return Err("invalid flag".into());
            }
            let opponent = if c.side == Sides::White {
                Sides::Black
            } else {
                Sides::White
            };
            if game.winner != referee.can_mate(opponent).then_some(opponent) {
                return Err("invalid timeout winner".into());
            }
            return Ok(());
        }
        if c.elapsed >= remaining[index] || c.reply.mv != Some(game.record.plies[i].mv) {
            return Err("move after clock expiry".into());
        }
        remaining[index] = remaining[index]
            .checked_sub(c.elapsed)
            .and_then(|d| d.checked_add(game.control.increment))
            .ok_or("clock overflow")?;
        referee.play(game.record.plies[i].mv)?;
    }
    if game.winner != game.record.winner {
        return Err("winner mismatch".into());
    }
    replay_game(&game.record)
}

#[cfg(test)]
mod tests {
    use chess_kit_primitives::Square;

    use super::*;

    struct Clock(Vec<Duration>);

    impl MatchClock for Clock {
        fn now(&mut self) -> Duration {
            self.0.remove(0)
        }
    }

    struct Reply(bool);

    impl Player for Reply {
        fn name(&self) -> &str {
            "fake"
        }

        fn reset(&mut self) -> Result<(), String> {
            Ok(())
        }

        fn choose(&mut self, _: &str, _: &[Move], _: SearchDepth) -> Result<PlayerReply, String> {
            Err("untimed".into())
        }

        fn choose_timed(
            &mut self,
            _: &str,
            _: &[Move],
            _: SearchDepth,
            _: [Duration; 2],
            _: Duration,
        ) -> Result<PlayerReply, String> {
            if self.0 {
                return Err("engine failed".into());
            }
            Ok(PlayerReply {
                mv: Some(Move::new(Square::G6, Square::G7)),
                telemetry: None,
            })
        }
    }

    #[test]
    fn increment_is_added_after_debit_and_slow_call_flags() {
        let control = ClockControl {
            initial: Duration::from_secs(1),
            increment: Duration::from_secs(2),
        };
        let mut clock = Clock(vec![
            Duration::ZERO,
            Duration::from_millis(500),
            Duration::from_secs(1),
            Duration::from_secs(4),
        ]);
        let state = RefCell::new(State {
            clock: &mut clock,
            remaining: [control.initial; 2],
            control,
            evidence: Vec::new(),
            flagged: None,
        });
        let mut fake = Reply(false);
        let mut player = TimedPlayer {
            player: &mut fake,
            side: Sides::White,
            state: &state,
        };
        let depth = SearchDepth::new(1).unwrap();
        player.choose("", &[], depth).unwrap();
        assert_eq!(state.borrow().remaining[0], Duration::from_millis(2500));
        assert!(player.choose("", &[], depth).is_err());
        assert_eq!(state.borrow().flagged, Some(Sides::White));
    }

    #[test]
    fn exact_boundary_flags_before_mating_move_and_replays_as_draw_for_bare_king() {
        let control = ClockControl {
            initial: Duration::from_secs(1),
            increment: Duration::from_secs(2),
        };
        let mut clock = Clock(vec![Duration::ZERO, Duration::from_secs(1)]);
        let game = play_timed_with_clock(
            (&mut Reply(false), &mut Reply(false)),
            "7k/8/5KQ1/8/8/8/8/8 w - - 0 1",
            &[],
            SearchDepth::new(1).unwrap(),
            2,
            control,
            &mut clock,
        )
        .unwrap();
        assert_eq!(game.flagged, Some(Sides::White));
        assert_eq!(game.winner, None);
        assert!(game.record.plies.is_empty());
        replay_timed(&game).unwrap();
    }

    #[test]
    fn timely_mate_and_failure_have_distinct_results() {
        for failed in [false, true] {
            let control = ClockControl {
                initial: Duration::from_secs(1),
                increment: Duration::from_secs(2),
            };
            let mut clock = Clock(vec![Duration::ZERO, Duration::from_millis(500)]);
            let result = play_timed_with_clock(
                (&mut Reply(failed), &mut Reply(false)),
                "7k/8/5KQ1/8/8/8/8/8 w - - 0 1",
                &[],
                SearchDepth::new(1).unwrap(),
                2,
                control,
                &mut clock,
            );
            if failed {
                assert_eq!(result.unwrap_err().reason, "engine failed");
            } else {
                let game = result.unwrap();
                assert_eq!(game.winner, Some(Sides::White));
                replay_timed(&game).unwrap();
            }
        }
    }
}
