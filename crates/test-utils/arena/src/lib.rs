mod clock;
mod game;
mod openings;
mod process;
mod uci;
mod workers;

use std::time::Duration;

use chess_kit_attack_table::DefaultAttackTable;
use chess_kit_movegen::{DefaultMoveGenerator, MoveGenerator};
use chess_kit_position::{
    DefaultPosition, Fen, PositionAttacks, PositionHistory, PositionMoves, PositionSnapshot,
    PositionView, Setup,
};
use chess_kit_primitives::{
    Bitboard, Black, Castling, Move, MoveList, MoveType, Pieces, Side, Sides, Square, White,
};

pub use game::EnginePlayer;

pub use process::UciPlayer;

pub use uci::UciProcess;

pub use clock::SystemClock;

pub use clock::{
    ClockControl, ClockEvidence, TimedGame, play_timed, play_timed_with_clock, replay_timed,
};

pub use game::{GameFailure, GameRecord, PlayerReply, PlyRecord, play_game, replay_game};

pub use openings::DefaultOpeningSchedule;
pub use openings::parse_openings;
pub use openings::write_schedule;

pub use workers::DefaultPairExecutor;
pub use workers::WorkerSummary;

/// `PairExecutor` executes complete pairs and consumes their results in order.
///
/// @trait
pub trait PairExecutor {
    /// `execute` bounds work and retained results to one window of workers.
    ///
    /// A false consumer result ends sampling after that pair. Running work is
    /// joined and surplus results are delivered to the exclusion callback.
    /// Cancellation is cooperative between windows; local calls must return
    /// before the executor can finish. A worker panic becomes an error.
    /// Consumer errors invalidate the run; the consumer owns persistence of
    /// the value it received. Callbacks must not panic.
    ///
    /// @param: inputs - realized schedule in canonical pair order
    /// @param: workers - positive concurrency cap
    /// @param: cancellation - externally owned cooperative stop signal
    /// @param: work - isolated pair execution
    /// @param: consume - ordered result persistence and stopping decision
    /// @param: surplus - persistence of dispatched but excluded results
    /// @return: consumed prefix and diagnostics, or invalid worker configuration
    fn execute<T, R, W, C, S>(
        inputs: &[T],
        workers: usize,
        cancellation: &std::sync::atomic::AtomicBool,
        work: W,
        consume: C,
        surplus: S,
    ) -> Result<WorkerSummary, String>
    where
        T: Sync,
        R: Send,
        W: Fn(&T) -> Result<R, String> + Sync,
        C: FnMut(&T, R) -> Result<bool, String>,
        S: FnMut(&T, Result<R, String>);
}

/// `MatchClock` supplies monotonic elapsed time for orchestration tests.
///
/// @trait
pub trait MatchClock {
    /// `now` returns elapsed monotonic time.
    ///
    /// @return: elapsed time since an arbitrary fixed origin
    fn now(&mut self) -> Duration;
}

/// `Opening` retains the source base and complete legal move prefix.
///
/// @type
#[derive(Clone, Debug)]
pub struct Opening {
    pub id: String,
    pub fen: String,
    pub moves: Vec<Move>,
}

/// `ScheduledGame` records the realized order and both color assignments.
///
/// @type
#[derive(Clone, Debug)]
pub struct ScheduledGame {
    pub pair_id: u64,
    pub opening_index: usize,
    pub opening: Opening,
    pub candidate_white: bool,
    pub depth: chess_kit_primitives::SearchDepth,
}

/// `OpeningSchedule` validates disjoint suites and returns complete pairs.
///
/// @trait
pub trait OpeningSchedule {
    /// `schedule` uses a pinned SplitMix64 Fisher-Yates shuffle.
    ///
    /// @param: development - unique positions available for sampling
    /// @param: reserved - disjoint positions excluded from development play
    /// @param: games - positive even game count, within the development capacity
    /// @param: seed - reproducible shuffle seed
    /// @param: depth - identical search depth for both colors
    /// @return: realized order, or an error for invalid suites or game count
    fn schedule(
        &self,
        development: &[Opening],
        reserved: &[Opening],
        games: usize,
        seed: u64,
        depth: chess_kit_primitives::SearchDepth,
    ) -> Result<Vec<ScheduledGame>, String>;
}

/// `Player` supplies moves for a complete authoritative history.
/// Local players are trusted and cannot be forcibly interrupted.
///
/// @trait
pub trait Player {
    /// `finish` finalizes optional external resources after the last game.
    ///
    /// @return: success or a diagnostic persistence error
    /// @side-effects: may close a process and write logs
    fn finish(&mut self) -> Result<(), String> {
        Ok(())
    }

    /// `choose_timed` applies remaining time and increment to a search.
    ///
    /// @param: _fen - base position
    /// @param: _history - complete move history
    /// @param: _depth - search cap
    /// @param: _remaining - White and Black clocks in that order
    /// @param: _increment - credited after a timely reply
    /// @return: reply or an explicit unsupported error
    /// @side-effects: setup and search consume the moving player's clock
    fn choose_timed(
        &mut self,
        _fen: &str,
        _history: &[Move],
        _depth: chess_kit_primitives::SearchDepth,
        _remaining: [std::time::Duration; 2],
        _increment: std::time::Duration,
    ) -> Result<PlayerReply, String> {
        Err("timed search unsupported".into())
    }

    /// `name` identifies the player.
    ///
    /// @return: display name recorded for this color
    fn name(&self) -> &str;

    /// `reset` clears game state before a new game.
    ///
    /// @return: failure if the player cannot start a fresh game
    /// @side-effects: clears prior search state
    fn reset(&mut self) -> Result<(), String>;

    /// `choose` searches the supplied root and complete move history.
    ///
    /// @param: fen - initial board before the opening prefix
    /// @param: history - all validated moves including the opening
    /// @param: depth - positive search depth limit
    /// @return: proposed move with optional measurements, or player error
    /// @side-effects: updates player state for this search
    fn choose(
        &mut self,
        fen: &str,
        history: &[chess_kit_primitives::Move],
        depth: chess_kit_primitives::SearchDepth,
    ) -> Result<PlayerReply, String>;
}

/// `Termination` records a reached game result. Claims are automatic match policy.
///
/// @type
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Termination {
    Checkmate,
    Stalemate,
    Repetition,
    FiftyMoveRule,
    DeadMaterial,
}

/// `GameReferee` owns legal play and automatic match adjudication.
///
/// @trait
pub trait GameReferee {
    /// `can_mate` excludes bare kings from timeout wins.
    ///
    /// @param: side - potential timeout winner
    /// @return: whether the side has mating material under the arena policy
    fn can_mate(&self, side: Sides) -> bool;

    /// `turn` identifies the side to move on the authoritative board.
    ///
    /// @return: side to move
    fn turn(&self) -> Sides;

    /// `legal_moves` produces canonical move encodings.
    ///
    /// @return: legal moves for the side to move
    fn legal_moves(&self) -> MoveList;

    /// `play` applies a canonical legal move to a live game.
    ///
    /// @param: requested - move including special move flags
    /// @return: error without mutation for terminal, illegal or over-limit play
    /// @side-effects: advances the board and appends the move on success
    fn play(&mut self, requested: Move) -> Result<(), String>;

    /// `moves` exposes the history since the starting position.
    ///
    /// @return: validated opening prefix followed by played moves
    fn moves(&self) -> &[Move];

    /// `termination` checks mate and stalemate before automatic draw claims.
    ///
    /// @return: reason for the result, or None while play may continue
    fn termination(&self) -> Option<Termination>;
}

/// `Referee` validates moves and retains the opening's repetition history.
/// A bare FEN establishes the beginning of known repetition history.
pub struct Referee {
    position: DefaultPosition<DefaultAttackTable>,
    moves: Vec<Move>,
    identities: Vec<(PositionSnapshot, Castling, Option<Square>)>,
}

impl Referee {
    /// `from_fen` validates the root and every opening move before accepting it.
    pub fn from_fen(fen: &str, opening: &[Move]) -> Result<Self, String> {
        let fen = Fen::try_from(fen).map_err(|e| e.to_string())?;
        let setup = Setup::from(fen);
        if setup.fullmoves() > u32::MAX - 10_000 {
            return Err("fullmove counter would overflow during play".into());
        }
        // The FEN parser checks the target rank but cannot infer a legal double push.
        if let Some(target) = setup.en_passant() {
            let i = target.idx();
            let (rank, pawn, origin, side) = match setup.side_to_move() {
                Sides::White => (5, i - 8, i + 8, Sides::Black),
                Sides::Black => (2, i + 8, i - 8, Sides::White),
            };
            if target.rank().idx() != rank
                || setup.halfmoves() != 0
                || setup.pieces()[i].is_some()
                || setup.pieces()[origin].is_some()
                || setup.pieces()[pawn] != Some((side, Pieces::Pawn))
            {
                return Err("inconsistent en passant target".into());
            }
        }

        let mut referee = Self {
            position: DefaultPosition::from(setup),
            moves: Vec::new(),
            identities: Vec::new(),
        };
        let board = &referee.position;
        let illegal_check =
            match board.turn() {
                Sides::White => board
                    .is_attacked::<Black>(board.king_square::<Black>(), board.total_occupancy()),
                Sides::Black => board
                    .is_attacked::<White>(board.king_square::<White>(), board.total_occupancy()),
            };
        if illegal_check
            || !referee.valid_material::<White>(Square::E1, Square::A1, Square::H1)
            || !referee.valid_material::<Black>(Square::E8, Square::A8, Square::H8)
        {
            return Err("illegal starting position".into());
        }

        referee.identities.push(referee.identity());
        for &mv in opening {
            referee.play(mv)?;
        }
        Ok(referee)
    }

    fn valid_material<S: Side>(&self, king: Square, queen_rook: Square, king_rook: Square) -> bool {
        let p = &self.position;
        let pawns = p.get_piece::<S>(Pieces::Pawn);
        let rooks = p.get_piece::<S>(Pieces::Rook);
        let rights = p.castling();
        p.occupancy::<S>().count_ones() <= 16
            && pawns.count_ones() <= 8
            && !pawns.into_iter().any(|sq| matches!(sq.rank().idx(), 0 | 7))
            && (!rights.can_castle::<S>() || p.king_square::<S>() == king)
            && (!rights.kingside::<S>() || (rooks & Bitboard::square(king_rook)).not_empty())
            && (!rights.queenside::<S>() || (rooks & Bitboard::square(queen_rook)).not_empty())
    }

    fn identity(&self) -> (PositionSnapshot, Castling, Option<Square>) {
        let ep = self.position.en_passant().is_some()
            && self
                .legal_moves()
                .as_slice()
                .iter()
                .any(|mv| matches!(mv.type_of(), MoveType::EnPassant));
        (
            PositionSnapshot::from(&self.position),
            self.position.castling(),
            self.position.en_passant().filter(|_| ep),
        )
    }
}

impl GameReferee for Referee {
    /// @impl: GameReferee::can_mate
    fn can_mate(&self, side: Sides) -> bool {
        match side {
            Sides::White => self.position.occupancy::<White>().count_ones() > 1,
            Sides::Black => self.position.occupancy::<Black>().count_ones() > 1,
        }
    }

    /// @impl: GameReferee::turn
    fn turn(&self) -> Sides {
        self.position.turn()
    }

    /// @impl: GameReferee::legal_moves
    fn legal_moves(&self) -> MoveList {
        let mut moves = MoveList::new();
        DefaultMoveGenerator::<DefaultAttackTable>::new()
            .generate_legal_moves(&self.position, &mut moves);
        moves
    }

    /// @impl: GameReferee::play
    fn play(&mut self, requested: Move) -> Result<(), String> {
        if self.termination().is_some() {
            return Err("game is already terminal".into());
        }
        if self.moves.len() >= 10_000 {
            return Err("game exceeds referee safety limit".into());
        }

        let mv = self
            .legal_moves()
            .as_slice()
            .iter()
            .copied()
            .find(|mv| *mv == requested)
            .ok_or("illegal move")?;
        let _ = self.position.play_unchecked(mv);
        self.identities.push(self.identity());
        self.position.forget_history();
        self.moves.push(mv);
        Ok(())
    }

    /// @impl: GameReferee::moves
    fn moves(&self) -> &[Move] {
        &self.moves
    }

    /// @impl: GameReferee::termination
    fn termination(&self) -> Option<Termination> {
        if self.legal_moves().as_slice().is_empty() {
            return Some(if self.position.checkers().not_empty() {
                Termination::Checkmate
            } else {
                Termination::Stalemate
            });
        }
        if self
            .identities
            .iter()
            .filter(|id| Some(*id) == self.identities.last())
            .count()
            >= 3
        {
            return Some(Termination::Repetition);
        }
        if self.position.fifty_move_claim_available() {
            return Some(Termination::FiftyMoveRule);
        }

        // Recognize only proven cases. Two knights can participate in mate.
        let p = &self.position;
        let occupied = p.total_occupancy().count_ones();
        let minors = p.get_piece::<White>(Pieces::Bishop).count_ones()
            + p.get_piece::<Black>(Pieces::Bishop).count_ones()
            + p.get_piece::<White>(Pieces::Knight).count_ones()
            + p.get_piece::<Black>(Pieces::Knight).count_ones();
        if occupied == 2 || (occupied == 3 && minors == 1) {
            return Some(Termination::DeadMaterial);
        }
        let bishops = p.get_piece::<White>(Pieces::Bishop) | p.get_piece::<Black>(Pieces::Bishop);
        if occupied == 2 + bishops.count_ones() {
            let mut colors = [false; 2];
            for square in Square::ALL {
                if (bishops & Bitboard::square(square)).not_empty() {
                    colors[(square.rank().idx() + square.file().idx()) % 2] = true;
                }
            }
            if !colors[0] || !colors[1] {
                return Some(Termination::DeadMaterial);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_possible_mate_from_forced_mate() {
        assert_eq!(
            Referee::from_fen("4k3/8/8/8/8/8/8/NN2K3 w - - 0 1", &[])
                .unwrap()
                .termination(),
            None
        );
        assert_eq!(
            Referee::from_fen("4k3/8/8/8/8/8/8/N3K3 w - - 0 1", &[])
                .unwrap()
                .termination(),
            Some(Termination::DeadMaterial)
        );
    }

    #[test]
    fn mate_precedes_clock_claim() {
        assert_eq!(
            Referee::from_fen("7k/6Q1/5K2/8/8/8/8/8 b - - 100 1", &[])
                .unwrap()
                .termination(),
            Some(Termination::Checkmate)
        );
    }

    #[test]
    fn history_compaction_and_invalid_move_preserve_board() {
        let mut referee = Referee::from_fen("4k3/8/8/8/8/8/8/R3K3 w - - 0 1", &[]).unwrap();

        assert_eq!(referee.identities.len(), 1);
        // Invalid replies must preserve both board identity and history.
        let before = referee.identity();
        let illegal = Move::default();
        assert!(referee.play(illegal).is_err());
        assert_eq!(before, referee.identity());
    }

    fn play_text(referee: &mut Referee, text: &str) {
        let mv = referee
            .legal_moves()
            .as_slice()
            .iter()
            .copied()
            .find(|mv| mv.to_string() == text)
            .unwrap();
        referee.play(mv).unwrap();
    }

    #[test]
    fn repetition_includes_opening_and_ignores_compacted_undo() {
        let mut referee = Referee::from_fen(
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            &[],
        )
        .unwrap();
        for mv in ["g1f3", "g8f6", "f3g1", "f6g8"] {
            play_text(&mut referee, mv);
        }
        assert_eq!(referee.termination(), None);
        for mv in ["g1f3", "g8f6", "f3g1", "f6g8"] {
            play_text(&mut referee, mv);
        }
        assert_eq!(referee.termination(), Some(Termination::Repetition));
    }

    #[test]
    fn dead_bishops_and_clock_claims() {
        assert_eq!(
            Referee::from_fen("4kb2/8/8/8/8/8/8/2B1K3 w - - 0 1", &[])
                .unwrap()
                .termination(),
            Some(Termination::DeadMaterial)
        );
        assert_eq!(
            Referee::from_fen("4k3/8/8/8/8/8/8/R3K3 w - - 100 1", &[])
                .unwrap()
                .termination(),
            Some(Termination::FiftyMoveRule)
        );
    }

    #[test]
    fn illegal_roots_are_rejected_before_play() {
        for fen in [
            "4k3/8/8/8/8/8/8/4K3 w K - 0 1",
            "4k3/8/8/8/8/8/8/4R1K1 w - - 0 1",
            "4k3/8/8/8/8/8/8/P3K3 w - - 0 1",
            "4k3/8/8/4P3/8/8/8/4K3 w - d6 0 2",
        ] {
            assert!(Referee::from_fen(fen, &[]).is_err());
        }
    }

    #[test]
    fn identity_requires_castling_rights_and_legal_en_passant() {
        let key = |fen| Referee::from_fen(fen, &[]).unwrap().identity();
        assert_ne!(
            key("4k3/8/8/8/8/8/8/4K2R w K - 0 1"),
            key("4k3/8/8/8/8/8/8/4K2R w - - 0 1")
        );
        assert_ne!(
            key("4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 2"),
            key("4k3/8/8/3pP3/8/8/8/4K3 w - - 0 2")
        );
        assert_eq!(
            key("k3r3/8/8/3pP3/8/8/8/4K3 w - d6 0 2"),
            key("k3r3/8/8/3pP3/8/8/8/4K3 w - - 0 2")
        );
    }

    #[test]
    fn irreversible_moves_reset_the_claim_clock() {
        for (fen, mv) in [
            ("4k3/8/8/8/8/8/P7/4K3 w - - 99 51", "a2a3"),
            ("4k3/8/8/8/8/8/p7/R3K3 w - - 99 51", "a1a2"),
        ] {
            let mut referee = Referee::from_fen(fen, &[]).unwrap();
            play_text(&mut referee, mv);
            assert_eq!(referee.termination(), None);
        }
    }

    #[test]
    fn long_openings_replay_beyond_the_undo_stack() {
        let fen = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
        let mut referee = Referee::from_fen(fen, &[]).unwrap();
        let mut seed = 42u64;
        for _ in 0..260 {
            let moves = referee.legal_moves();
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            referee
                .play(moves.as_slice()[(seed >> 32) as usize % moves.as_slice().len()])
                .unwrap();
        }

        let replay = Referee::from_fen(fen, referee.moves()).unwrap();
        assert_eq!(referee.identity(), replay.identity());
        assert_eq!(referee.termination(), replay.termination());
    }
}
