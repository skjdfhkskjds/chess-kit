use std::time::{Duration, Instant};

use chess_kit_attack_table::DefaultAttackTable;
use chess_kit_eval::{Accumulator, DefaultAccumulator, EvalState, PSQTEvalState};
use chess_kit_movegen::{DefaultMoveGenerator, MoveGenerator};
use chess_kit_position::{
    DefaultPosition, Fen, PositionHistory, PositionMoves, PositionSnapshot, PositionView, Setup,
};
use chess_kit_primitives::{Move, MoveList, MoveType, SearchDepth, Sides};
use chess_kit_search::{Negamax, SearchNode, iterative_deepening_until};
use chess_kit_transposition::{DefaultTranspositionTable, TranspositionTable};

use crate::{
    Engine, EngineConfig, EngineError, PositionBase, PositionProvider, SearchLimits, SearchOutcome,
};

type EnginePosition = DefaultPosition<DefaultAttackTable>;

type EngineMoveGenerator = DefaultMoveGenerator<DefaultAttackTable>;

type EngineTranspositionTable = DefaultTranspositionTable<SearchNode>;

/// `DefaultEngine` preserves the PSQT session used by existing clients.
///
/// @type
pub type DefaultEngine = EngineSession<PSQTEvalState>;

/// `EngineSession` is the composed, protocol-agnostic chess engine session
///
/// It owns the live position, evaluation accumulator, transposition table, and
/// search algorithm. Presentation layers should call this API rather than
/// wiring toolkit crates themselves
///
/// @type
pub struct EngineSession<E: EvalState> {
    position: EnginePosition,
    move_generator: EngineMoveGenerator,
    accumulator: DefaultAccumulator<E>,
    transposition_table: EngineTranspositionTable,
    search: Negamax,
    hash_size_mb: usize,
}

impl<E: EvalState> EngineSession<E> {
    /// new creates an engine at the standard starting position
    ///
    /// @param: configuration - construction-time engine settings
    /// @return: initialized engine, or an engine error
    pub fn new(configuration: EngineConfig) -> Result<Self, EngineError> {
        let (position, accumulator) = Self::build_position(PositionBase::StartPos, &[])?;

        Ok(Self {
            position,
            move_generator: EngineMoveGenerator::new(),
            accumulator,
            transposition_table: EngineTranspositionTable::new(
                configuration.transposition_table_size_mb,
            ),
            search: Negamax::new(),
            hash_size_mb: configuration.transposition_table_size_mb,
        })
    }

    /// name returns the engine name advertised to presentation adapters
    ///
    /// @return: engine name
    pub fn name(&self) -> &'static str {
        concat!("chess-kit ", env!("CARGO_PKG_VERSION"))
    }

    /// author returns the engine author advertised to presentation adapters
    ///
    /// @return: engine author
    pub fn author(&self) -> &'static str {
        "chess-kit contributors"
    }

    /// legal_moves returns the legal moves available in the current position
    ///
    /// @return: legal move list for the side to move
    pub fn legal_moves(&self) -> Vec<Move> {
        self.primitive_legal_moves().as_slice().to_vec()
    }

    /// primitive_legal_moves returns the movegen representation used internally
    ///
    /// @return: generated legal moves for the current position
    fn primitive_legal_moves(&self) -> MoveList {
        let mut legal_moves = MoveList::new();
        self.move_generator
            .generate_legal_moves(&self.position, &mut legal_moves);
        legal_moves
    }

    /// build_position builds a complete replacement engine position
    ///
    /// Building replacement state first prevents malformed updates from leaving
    /// the live engine partially updated
    ///
    /// @param: base - root position before applying moves
    /// @param: moves - ordered moves to apply
    /// @return: replacement position and accumulator, or an engine error
    fn build_position(
        base: PositionBase,
        moves: &[Move],
    ) -> Result<(EnginePosition, DefaultAccumulator<E>), EngineError> {
        let fen = match &base {
            PositionBase::StartPos => Fen::default(),
            PositionBase::Fen(fen) => Fen::try_from(fen.as_str())
                .map_err(|error| EngineError::new(format!("invalid FEN: {error}")))?,
        };

        let mut position = EnginePosition::from(Setup::from(fen));
        let eval = E::from_position(&position);
        let mut accumulator = DefaultAccumulator::<E>::new();
        accumulator.push(eval);
        let move_generator = EngineMoveGenerator::new();

        // Keep the last hundred plies for repetition checks and reserve
        // stack space for search. The arena owns full adjudication history.
        let retained_start = moves.len().saturating_sub(100);
        for (index, requested_move) in moves.iter().enumerate() {
            if index > 0 && index <= retained_start && (index % 100 == 0 || index == retained_start)
            {
                position.forget_history();
                let latest = *accumulator.latest();
                accumulator.reset();
                accumulator.push(latest);
            }

            let mv = find_legal_move(&move_generator, &position, *requested_move)?;
            let eval = accumulator.push_next();
            let delta = position.play_unchecked(mv);
            eval.apply(delta);
        }

        Ok((position, accumulator))
    }
}

impl<E: EvalState> Engine for EngineSession<E> {
    /// @impl: Engine::hash_size_mb
    fn hash_size_mb(&self) -> Option<usize> {
        Some(self.hash_size_mb)
    }

    /// @impl: Engine::set_hash_size_mb
    fn set_hash_size_mb(&mut self, size: usize) -> Result<(), EngineError> {
        if !(1..=4096).contains(&size) {
            return Err(EngineError::new("Hash must be between 1 and 4096 MiB"));
        }
        self.transposition_table.resize(size);
        self.hash_size_mb = size;
        Ok(())
    }

    /// @impl: Engine::name
    fn name(&self) -> &str {
        self.name()
    }

    /// @impl: Engine::author
    fn author(&self) -> &str {
        self.author()
    }

    /// @impl: Engine::new_game
    fn new_game(&mut self) -> Result<(), EngineError> {
        (self.position, self.accumulator) = Self::build_position(PositionBase::StartPos, &[])?;
        self.transposition_table.clear();
        self.search = Negamax::new();
        Ok(())
    }

    /// @impl: Engine::set_position
    fn set_position(&mut self, base: PositionBase, moves: &[Move]) -> Result<(), EngineError> {
        (self.position, self.accumulator) = Self::build_position(base, moves)?;
        Ok(())
    }

    /// @impl: Engine::play
    fn play(&mut self, requested_move: Move) -> Result<(), EngineError> {
        let mv = find_legal_move(&self.move_generator, &self.position, requested_move)?;
        let eval = self.accumulator.push_next();
        let delta = self.position.play_unchecked(mv);
        eval.apply(delta);
        Ok(())
    }

    /// @impl: Engine::search
    fn search(&mut self, limits: &SearchLimits) -> Result<SearchOutcome, EngineError> {
        let started = Instant::now();
        let deadline = time_limit(limits, self.position.turn())
            .and_then(|time_limit| started.checked_add(time_limit));
        let completed = iterative_deepening_until(
            &mut self.search,
            &mut self.position,
            &self.move_generator,
            &mut self.transposition_table,
            &mut self.accumulator,
            limits.maximum_depth.get(),
            deadline,
        );
        let depth = SearchDepth::new(completed.depth)
            .expect("iterative deepening always completes positive depth one");

        Ok(SearchOutcome::from((
            completed.result,
            depth,
            started.elapsed(),
        )))
    }

    /// @impl: Engine::search_nodes
    fn search_nodes(
        &mut self,
        limits: &SearchLimits,
        budget: std::num::NonZeroU64,
    ) -> Result<crate::NodeSearchOutcome, EngineError> {
        let started = Instant::now();
        let deadline = time_limit(limits, self.position.turn())
            .and_then(|duration| started.checked_add(duration));
        let result = chess_kit_search::iterative_deepening_bounded(
            &mut self.search,
            &mut self.position,
            &self.move_generator,
            &mut self.transposition_table,
            &mut self.accumulator,
            chess_kit_search::NodeLimits {
                maximum_depth: limits.maximum_depth.get(),
                deadline,
                budget,
            },
        );
        let elapsed = started.elapsed();
        let completed = result.completed.map(|iteration| {
            let mut outcome = SearchOutcome::from((
                iteration.result,
                SearchDepth::new(iteration.depth).expect("completed positive depth"),
                elapsed,
            ));
            outcome.nodes = result.nodes;
            outcome
        });
        Ok(crate::NodeSearchOutcome {
            best_move: result.best_move,
            completed,
            nodes: result.nodes,
            elapsed,
        })
    }

    /// @impl: Engine::has_legal_moves
    fn has_legal_moves(&self) -> bool {
        !self.primitive_legal_moves().as_slice().is_empty()
    }
}

/// `time_limit` allocates thinking time from fixed move time or the active
/// side's game clock.
///
/// Clock allocation spends one equal share of the remaining control plus the
/// increment, while retaining a small reserve for scheduling and protocol
/// overhead.
///
/// @param: limits - caller-supplied search constraints
/// @param: side - side whose clock is currently running
/// @return: allocated thinking time, or None for an untimed search
fn time_limit(limits: &SearchLimits, side: Sides) -> Option<Duration> {
    if let Some(move_time) = limits.move_time {
        return Some(move_time);
    }

    let (remaining, increment) = match side {
        Sides::White => (
            limits.white_time?,
            limits.white_increment.unwrap_or_default(),
        ),
        Sides::Black => (
            limits.black_time?,
            limits.black_increment.unwrap_or_default(),
        ),
    };
    let moves_to_go = limits.moves_to_go.unwrap_or(30).max(1);
    let desired = remaining / moves_to_go + increment;
    let reserve = Duration::from_millis(10).min(remaining / 2);
    Some(desired.min(remaining.saturating_sub(reserve)))
}

impl<E: EvalState> PositionProvider for EngineSession<E> {
    /// @impl: PositionProvider::position
    fn position(&self) -> PositionSnapshot {
        PositionSnapshot::from(&self.position)
    }
}

/// find_legal_move resolves an engine move against the current legal moves
///
/// @param: move_generator - move generator used to enumerate legal moves
/// @param: position - position to search from
/// @param: requested_move - protocol-neutral move requested by a caller
/// @return: matching legal move, or an engine error
fn find_legal_move(
    move_generator: &EngineMoveGenerator,
    position: &EnginePosition,
    requested_move: Move,
) -> Result<Move, EngineError> {
    let mut legal_moves = MoveList::new();
    move_generator.generate_legal_moves(position, &mut legal_moves);
    legal_moves
        .as_slice()
        .iter()
        .copied()
        .find(|mv| requested_move_matches(*mv, requested_move))
        .ok_or_else(|| EngineError::new("illegal move"))
}

/// requested_move_matches compares an adapter move with a generated legal move
///
/// Adapters cannot infer internal castle and en-passant flags from coordinate
/// notation, so non-promotion moves match by source and destination. Promotions
/// additionally require the same promoted piece
///
/// @param: legal_move - generated legal move containing complete move metadata
/// @param: requested_move - move supplied through the engine boundary
/// @return: true when both values describe the same playable move
fn requested_move_matches(legal_move: Move, requested_move: Move) -> bool {
    if legal_move.from() != requested_move.from() || legal_move.to() != requested_move.to() {
        return false;
    }

    match legal_move.type_of() {
        MoveType::Promotion => {
            requested_move.type_of() == MoveType::Promotion
                && legal_move.promoted_to() == requested_move.promoted_to()
        }
        _ => requested_move.type_of() != MoveType::Promotion,
    }
}

#[cfg(test)]
mod tests {
    use chess_kit_position::PositionView;
    use chess_kit_primitives::{Pieces, Sides, Square};

    use super::*;

    const TEST_TRANSPOSITION_TABLE_SIZE_MB: usize = 1;

    fn engine() -> DefaultEngine {
        DefaultEngine::new(EngineConfig::new(TEST_TRANSPOSITION_TABLE_SIZE_MB)).unwrap()
    }

    #[test]
    fn position_applies_legal_move_history() {
        let mut engine = engine();
        engine
            .set_position(
                PositionBase::StartPos,
                &[
                    Move::new(Square::E2, Square::E4),
                    Move::new(Square::E7, Square::E5),
                ],
            )
            .unwrap();

        assert_eq!(engine.position.piece_at(Square::E4), Pieces::Pawn);
        assert_eq!(engine.position.piece_at(Square::E5), Pieces::Pawn);
        assert_eq!(engine.position.turn(), Sides::White);
    }

    #[test]
    fn search_returns_a_legal_move() {
        let mut engine = engine();
        let outcome = engine
            .search(&SearchLimits::depth(SearchDepth::new(1).unwrap()))
            .unwrap();

        assert!(outcome.best_move.is_some());
        assert_eq!(outcome.depth.get(), 1);
        assert!(outcome.nodes > 1);
    }

    #[test]
    fn play_rejects_illegal_moves_without_changing_turn() {
        let mut engine = engine();
        let turn = engine.position.turn();

        let illegal = Move::new(Square::E2, Square::E5);
        assert!(engine.play(illegal).is_err());
        assert_eq!(engine.position.turn(), turn);
    }

    #[test]
    fn play_resolves_coordinate_only_castling_moves() {
        let mut engine = engine();
        engine
            .set_position(
                PositionBase::Fen("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1".to_owned()),
                &[],
            )
            .unwrap();

        engine.play(Move::new(Square::E1, Square::G1)).unwrap();

        assert_eq!(engine.position.piece_at(Square::G1), Pieces::King);
        assert_eq!(engine.position.piece_at(Square::F1), Pieces::Rook);
    }

    #[test]
    fn search_depth_rejects_non_positive_values() {
        assert!(SearchDepth::new(0).is_err());
        assert!(SearchDepth::new(-1).is_err());
    }

    #[test]
    fn expired_time_limit_returns_the_completed_depth_one_fallback() {
        let mut engine = engine();
        let outcome = engine
            .search(&SearchLimits::move_time(Duration::ZERO))
            .unwrap();

        assert!(outcome.best_move.is_some());
        assert_eq!(outcome.depth.get(), 1);
    }

    #[test]
    fn clock_allocation_uses_the_active_sides_time_and_increment() {
        let limits = SearchLimits {
            maximum_depth: SearchDepth::MAX,
            move_time: None,
            white_time: Some(Duration::from_secs(90)),
            black_time: Some(Duration::from_secs(60)),
            white_increment: Some(Duration::from_secs(1)),
            black_increment: Some(Duration::from_secs(2)),
            moves_to_go: Some(30),
        };

        assert_eq!(
            time_limit(&limits, Sides::White),
            Some(Duration::from_secs(4))
        );
        assert_eq!(
            time_limit(&limits, Sides::Black),
            Some(Duration::from_secs(4))
        );
    }

    #[test]
    fn has_legal_moves_is_true_from_the_start_position() {
        let engine = engine();
        assert!(engine.has_legal_moves());
    }

    #[test]
    fn position_exposes_a_protocol_neutral_snapshot() {
        let engine = engine();
        let snapshot = PositionProvider::position(&engine);

        assert_eq!(snapshot.side_to_move(), Sides::White);
        assert_eq!(
            snapshot.piece_at(Square::E1),
            Some((Sides::White, Pieces::King))
        );
    }

    #[test]
    fn strict_node_budgets_restore_state_and_keep_honest_metadata() {
        for budget in [1, 2, 20, 21, 40, 100, 200] {
            let mut first = engine();
            let mut second = engine();
            let limits = SearchLimits::depth(SearchDepth::new(4).unwrap());
            let result = first
                .search_nodes(&limits, std::num::NonZeroU64::new(budget).unwrap())
                .unwrap();
            let replay = second
                .search_nodes(&limits, std::num::NonZeroU64::new(budget).unwrap())
                .unwrap();
            assert!(result.nodes <= budget);
            assert_eq!(result.nodes, replay.nodes);
            assert_eq!(result.best_move, replay.best_move);
            assert!(result.best_move.is_some());
            if budget == 1 {
                assert!(result.completed.is_none());
            }
            first.play(result.best_move.unwrap()).unwrap();
            second.play(result.best_move.unwrap()).unwrap();
            assert_eq!(
                first.search(&limits).unwrap().score,
                second.search(&limits).unwrap().score
            );
        }
    }

    #[test]
    fn node_budget_completes_exact_depth_boundary() {
        let limits = SearchLimits::depth(SearchDepth::new(1).unwrap());
        let exact = engine().search(&limits).unwrap().nodes;
        let result = engine()
            .search_nodes(&limits, std::num::NonZeroU64::new(exact).unwrap())
            .unwrap();
        assert_eq!(result.nodes, exact);
        assert_eq!(result.completed.unwrap().depth.get(), 1);
        let short = engine()
            .search_nodes(&limits, std::num::NonZeroU64::new(exact - 1).unwrap())
            .unwrap();
        assert_eq!(short.nodes, exact - 1);
        assert!(short.completed.is_none());
    }

    #[test]
    fn node_budget_handles_mate_without_a_move() {
        let mut engine = engine();
        engine
            .set_position(
                PositionBase::Fen("7k/6Q1/6K1/8/8/8/8/8 b - - 0 1".into()),
                &[],
            )
            .unwrap();
        let result = engine
            .search_nodes(
                &SearchLimits::depth(SearchDepth::new(1).unwrap()),
                std::num::NonZeroU64::new(1).unwrap(),
            )
            .unwrap();
        assert_eq!(result.nodes, 1);
        assert!(result.best_move.is_none());
        assert!(result.completed.unwrap().score < -90_000);
    }

    #[test]
    fn interruption_inside_quiescence_restores_position_and_accumulator() {
        let mut engine = engine();
        engine
            .set_position(
                PositionBase::Fen("4k3/8/8/8/8/4r3/8/3QK3 w - - 0 1".into()),
                &[],
            )
            .unwrap();
        // Tactical replies require quiescence. Two nodes enter the root
        // and the first quiescence node before interrupting subsequent work.
        let key = engine.position.key();
        let score = engine.accumulator.latest_mut().score();
        let result = engine
            .search_nodes(
                &SearchLimits::depth(SearchDepth::new(1).unwrap()),
                std::num::NonZeroU64::new(2).unwrap(),
            )
            .unwrap();
        assert_eq!(result.nodes, 2);
        assert!(result.completed.is_none());
        assert_eq!(engine.position.key(), key);
        assert_eq!(engine.accumulator.latest_mut().score(), score);
        let completed = engine
            .search(&SearchLimits::depth(SearchDepth::new(1).unwrap()))
            .unwrap();
        assert!(completed.best_move.is_some());
    }
}

#[cfg(test)]
mod evaluator_tests {
    use chess_kit_eval::NoOpEvalState;
    use chess_kit_primitives::Square;

    use super::*;

    #[test]
    fn default_session_preserves_depth_three_reference_moves_and_scores() {
        // Recorded on a595265 with a fresh 1 MiB table per position.
        for (base, from, to, score) in [
            (PositionBase::StartPos, Square::E2, Square::E4, 60),
            (
                PositionBase::Fen("4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 2".into()),
                Square::E1,
                Square::D2,
                50,
            ),
        ] {
            let mut engine = DefaultEngine::new(EngineConfig::new(1)).unwrap();
            engine.set_position(base, &[]).unwrap();
            let result = engine
                .search(&SearchLimits::depth(SearchDepth::new(3).unwrap()))
                .unwrap();
            assert_eq!(result.best_move, Some(Move::new(from, to)));
            assert_eq!(result.score, score);
        }
    }

    fn check_session<E: EvalState>() -> i32 {
        let mut session = EngineSession::<E>::new(EngineConfig::new(1)).unwrap();
        let limits = SearchLimits::depth(SearchDepth::new(2).unwrap());
        let before = session.search(&limits).unwrap();

        session
            .set_position(PositionBase::StartPos, &[Move::new(Square::E2, Square::E4)])
            .unwrap();
        session.play(Move::new(Square::D7, Square::D5)).unwrap();
        session.play(Move::new(Square::E4, Square::D5)).unwrap();
        let score = session.accumulator.latest_mut().score();
        assert_eq!(score, E::from_position(&session.position).score());

        session.search(&limits).unwrap();
        session.new_game().unwrap();
        let after = session.search(&limits).unwrap();
        assert_eq!(
            (before.best_move, before.score, before.nodes),
            (after.best_move, after.score, after.nodes)
        );
        score
    }

    #[test]
    fn sessions_select_their_own_evaluator_and_reset_between_games() {
        assert_eq!(check_session::<NoOpEvalState>(), 0);
        assert_ne!(check_session::<PSQTEvalState>(), 0);
    }

    fn check_line<E: EvalState>(base: PositionBase, first: Option<MoveType>, mut seed: u64) {
        let mut session = EngineSession::<E>::new(EngineConfig::new(1)).unwrap();
        session.set_position(base, &[]).unwrap();
        let mut history = Vec::new();

        for ply in 0..64 {
            let legal = session.legal_moves();
            if legal.is_empty() {
                break;
            }
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let mv = match (ply, first) {
                (0, Some(kind)) => legal.into_iter().find(|mv| mv.type_of() == kind).unwrap(),
                _ => legal[(seed >> 32) as usize % legal.len()],
            };
            session.play(mv).unwrap();
            history.push(mv);
            assert_eq!(
                session.accumulator.latest_mut().score(),
                E::from_position(&session.position).score()
            );
        }

        while let Some(mv) = history.pop() {
            session.position.undo(mv);
            session.accumulator.pop();
            assert_eq!(
                session.accumulator.latest_mut().score(),
                E::from_position(&session.position).score()
            );
        }
    }

    #[test]
    fn incremental_and_restored_scores_match_full_rebuilds() {
        for (fen, kind) in [
            ("4k3/8/8/8/8/8/8/4K2R w K - 0 1", MoveType::Castle),
            ("4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 2", MoveType::EnPassant),
            ("4k3/P7/8/8/8/8/8/4K3 w - - 0 1", MoveType::Promotion),
        ] {
            check_line::<PSQTEvalState>(PositionBase::Fen(fen.into()), Some(kind), 42);
        }

        for seed in 0..8 {
            check_line::<PSQTEvalState>(PositionBase::StartPos, None, seed);
            check_line::<NoOpEvalState>(PositionBase::StartPos, None, seed);
        }
    }
}
