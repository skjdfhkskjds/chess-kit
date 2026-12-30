use std::num::NonZeroU64;

use chess_kit_engine::{Engine, EngineError, SearchLimits as EngineSearchLimits};
use chess_kit_primitives::{Move, SearchDepth};

use super::{PositionCommand, SearchInfo, SearchLimits, SearchResult, UciEngine, UciMove};

/// `UciAdapter` translates UCI protocol values to the protocol-neutral engine
/// boundary and translates engine search results back to UCI values.
///
/// The adapter lives in the communication crate so callers can use UCI without
/// implementing their own bridge to [`Engine`]
///
/// @marker: EngineT - protocol-neutral engine implementation
/// @type
pub struct UciAdapter<EngineT> {
    engine: EngineT,
    game_started: bool, // engine receiving translated UCI operations
    default_search_depth: SearchDepth, // depth used when a go command has no depth
}

impl<EngineT> UciAdapter<EngineT> {
    /// new wraps an engine session for UCI presentation
    ///
    /// @param: engine - protocol-neutral engine session
    /// @param: default_search_depth - fallback depth for unconstrained searches
    /// @return: UCI adapter
    pub const fn new(engine: EngineT, default_search_depth: SearchDepth) -> Self {
        Self {
            engine,
            game_started: false,
            default_search_depth,
        }
    }

    /// engine returns a shared reference to the wrapped engine
    ///
    /// @return: shared reference to the wrapped engine
    pub const fn engine(&self) -> &EngineT {
        &self.engine
    }

    /// engine_mut returns a mutable reference to the wrapped engine
    ///
    /// @return: mutable reference to the wrapped engine
    pub const fn engine_mut(&mut self) -> &mut EngineT {
        &mut self.engine
    }

    /// into_inner consumes the adapter and returns the wrapped engine
    ///
    /// @return: wrapped engine
    pub fn into_inner(self) -> EngineT {
        self.engine
    }
}

impl<EngineT> UciEngine for UciAdapter<EngineT>
where
    EngineT: Engine,
{
    type Error = EngineError;

    /// @impl: UciEngine::hash_size_mb
    fn hash_size_mb(&self) -> Option<usize> {
        self.engine.hash_size_mb()
    }

    /// @impl: UciEngine::set_hash
    fn set_hash(&mut self, size: usize) -> Result<(), Self::Error> {
        if self.game_started {
            return Err(EngineError::HashChangeDuringGame);
        }
        self.engine.set_hash_size_mb(size)
    }

    /// @impl: UciEngine::name
    fn name(&self) -> &str {
        self.engine.name()
    }

    /// @impl: UciEngine::author
    fn author(&self) -> &str {
        self.engine.author()
    }

    /// @impl: UciEngine::new_game
    fn new_game(&mut self) -> Result<(), Self::Error> {
        self.engine.new_game()?;
        self.game_started = false;
        Ok(())
    }

    /// @impl: UciEngine::set_position
    fn set_position(&mut self, command: &PositionCommand) -> Result<(), Self::Error> {
        self.game_started = true;
        let moves = command
            .moves
            .iter()
            .map(Move::try_from)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| EngineError::new(error.to_string()))?;
        self.engine.set_position(command.base.clone(), &moves)
    }

    /// @impl: UciEngine::search
    fn search(&mut self, limits: &SearchLimits) -> Result<SearchResult, Self::Error> {
        self.game_started = true;
        let has_clock = limits.move_time.is_some()
            || (limits.white_time.is_some() && limits.black_time.is_some());
        let maximum_depth = limits
            .depth
            .unwrap_or(if has_clock || limits.nodes.is_some() {
                SearchDepth::MAX
            } else {
                self.default_search_depth
            });
        let engine_limits = EngineSearchLimits {
            maximum_depth,
            move_time: limits.move_time,
            white_time: limits.white_time,
            black_time: limits.black_time,
            white_increment: limits.white_increment,
            black_increment: limits.black_increment,
            moves_to_go: limits.moves_to_go,
        };

        if let Some(nodes) = limits.nodes {
            let budget = NonZeroU64::new(nodes).ok_or(EngineError::ZeroNodeBudget)?;
            let outcome = self.engine.search_nodes(&engine_limits, budget)?;
            let mut result = SearchResult::new(outcome.best_move.map(UciMove::from));
            if let Some(completed) = outcome.completed {
                result.info = SearchInfo::from(&completed);
            }
            result.info.nodes = Some(outcome.nodes);
            result.info.elapsed = Some(outcome.elapsed);
            return Ok(result);
        }

        let outcome = self.engine.search(&engine_limits)?;
        Ok(SearchResult::from(outcome))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use chess_kit_engine::{NodeSearchOutcome, PositionBase, SearchOutcome};
    use chess_kit_primitives::{Pieces, Square};

    use super::*;

    #[derive(Default)]
    struct TestEngine {
        positions: Vec<(PositionBase, Vec<Move>)>,
        budget: Option<(u64, EngineSearchLimits)>,
    }

    impl Engine for TestEngine {
        fn name(&self) -> &str {
            "Adapter Test"
        }

        fn author(&self) -> &str {
            "Test Author"
        }

        fn new_game(&mut self) -> Result<(), EngineError> {
            Ok(())
        }

        fn set_position(&mut self, base: PositionBase, moves: &[Move]) -> Result<(), EngineError> {
            self.positions.push((base, moves.to_vec()));
            Ok(())
        }

        fn play(&mut self, _mv: Move) -> Result<(), EngineError> {
            Ok(())
        }

        fn search(&mut self, limits: &EngineSearchLimits) -> Result<SearchOutcome, EngineError> {
            Ok(SearchOutcome {
                best_move: Some(Move::new(Square::A7, Square::A8).with_promotion(Pieces::Queen)),
                depth: limits.maximum_depth,
                score: 15,
                nodes: 23,
                elapsed: Duration::from_millis(4),
            })
        }

        fn search_nodes(
            &mut self,
            limits: &EngineSearchLimits,
            budget: NonZeroU64,
        ) -> Result<NodeSearchOutcome, EngineError> {
            self.budget = Some((budget.get(), *limits));
            Ok(NodeSearchOutcome {
                best_move: Some(Move::new(Square::E2, Square::E4)),
                completed: None,
                nodes: budget.get(),
                elapsed: Duration::ZERO,
            })
        }

        fn has_legal_moves(&self) -> bool {
            true
        }
    }

    #[test]
    fn converts_uci_commands_and_engine_results_at_the_adapter_boundary() {
        let engine = TestEngine::default();
        let mut adapter = UciAdapter::new(engine, SearchDepth::new(4).unwrap());
        let position = PositionCommand {
            base: PositionBase::StartPos,
            moves: vec!["e2e4".parse().unwrap()],
        };

        adapter.set_position(&position).unwrap();
        let result = adapter
            .search(&SearchLimits {
                depth: Some(SearchDepth::new(3).unwrap()),
                ..SearchLimits::default()
            })
            .unwrap();

        assert_eq!(
            UciMove::from(adapter.engine().positions[0].1[0]).to_string(),
            "e2e4"
        );
        assert_eq!(result.best_move.unwrap().to_string(), "a7a8q");
        assert_eq!(result.info.depth.map(SearchDepth::get), Some(3));

        let default_result = adapter.search(&SearchLimits::default()).unwrap();
        assert_eq!(default_result.info.depth.map(SearchDepth::get), Some(4));
    }

    #[test]
    fn time_controls_search_to_the_engines_maximum_supported_depth() {
        let engine = TestEngine::default();
        let mut adapter = UciAdapter::new(engine, SearchDepth::new(4).unwrap());
        let result = adapter
            .search(&SearchLimits {
                move_time: Some(Duration::from_millis(50)),
                ..SearchLimits::default()
            })
            .unwrap();

        assert_eq!(result.info.depth, Some(SearchDepth::MAX));
    }

    #[test]
    fn node_budget_is_forwarded_without_fabricating_completed_metadata() {
        let mut adapter = UciAdapter::new(TestEngine::default(), SearchDepth::new(4).unwrap());
        let result = adapter
            .search(&SearchLimits {
                nodes: Some(1),
                ..SearchLimits::default()
            })
            .unwrap();

        assert_eq!(adapter.engine().budget.unwrap().0, 1);
        assert_eq!(
            adapter.engine().budget.unwrap().1.maximum_depth,
            SearchDepth::MAX
        );
        assert_eq!(result.info.nodes, Some(1));
        assert!(result.info.depth.is_none());
        assert!(result.info.score_cp.is_none());

        let error = adapter
            .search(&SearchLimits {
                nodes: Some(0),
                ..SearchLimits::default()
            })
            .unwrap_err();
        assert_eq!(error, EngineError::ZeroNodeBudget);
        assert_eq!(
            error.to_string(),
            "node budget must be positive, received 0"
        );
        assert_eq!(adapter.engine().budget.unwrap().0, 1);

        adapter
            .search(&SearchLimits {
                nodes: Some(20),
                depth: Some(SearchDepth::new(2).unwrap()),
                move_time: Some(Duration::ZERO),
                ..SearchLimits::default()
            })
            .unwrap();
        let (_, limits) = adapter.engine().budget.unwrap();
        assert_eq!(limits.maximum_depth.get(), 2);
        assert_eq!(limits.move_time, Some(Duration::ZERO));
    }
}

#[cfg(test)]
mod hash_tests {
    use std::io::Cursor;

    use crate::uci::run_with_io;

    use chess_kit_engine::{DefaultEngine, EngineConfig};

    use super::*;

    #[test]
    fn hash_negotiation_and_game_boundary_are_enforced() {
        let engine = DefaultEngine::new(EngineConfig::new(1)).unwrap();
        let mut adapter = UciAdapter::new(engine, SearchDepth::new(1).unwrap());
        assert_eq!(adapter.set_hash(0), Err(EngineError::HashSizeOutOfRange(0)));
        assert_eq!(adapter.engine().hash_size_mb(), Some(1));

        let mut output = Vec::new();
        let commands = [
            "uci",
            "setoption name Hash value 2",
            "position startpos",
            "setoption name Hash value 3",
            "ucinewgame",
            "setoption name Hash value 4",
            "isready",
            "quit",
        ]
        .join("\n");
        run_with_io(&mut adapter, Cursor::new(commands), &mut output).unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(text.contains("option name Hash type spin default 1 min 1 max 4096"));
        assert!(text.contains("send ucinewgame before changing Hash"));
        assert!(text.contains("readyok"));
        assert_eq!(adapter.engine().hash_size_mb(), Some(4));
    }
}
