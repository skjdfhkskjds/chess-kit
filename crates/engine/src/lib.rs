mod engine;
mod error;
mod types;

use std::num::NonZeroU64;
use std::time::Duration;

use chess_kit_primitives::Move;

pub use chess_kit_position::PositionSnapshot;
pub use engine::DefaultEngine;
pub use engine::EngineSession;
pub use error::EngineError;
pub use types::{EngineConfig, PositionBase, SearchLimits, SearchOutcome};

/// `Engine` is the protocol-agnostic session surface used by presentation
/// adapters
///
/// Presentation adapters should depend on this contract rather than composing
/// search, evaluation, and position state themselves.
///
/// @trait
pub trait Engine {
    /// `hash_size_mb` reports the configured table budget when supported.
    ///
    /// @return: configured MiB, or None for unsupported engines
    fn hash_size_mb(&self) -> Option<usize> {
        None
    }

    /// `set_hash_size_mb` changes the table budget between games.
    ///
    /// @param: size - table budget in MiB
    /// @return: error when unsupported or outside the accepted range
    /// @side-effects: replaces table contents on success
    fn set_hash_size_mb(&mut self, size: usize) -> Result<(), EngineError> {
        let _ = size;
        Err(EngineError::HashUnsupported)
    }

    /// name returns the engine's display name
    ///
    /// @return: engine display name
    fn name(&self) -> &str;

    /// author returns the engine author's display name
    ///
    /// @return: engine author display name
    fn author(&self) -> &str;

    /// new_game resets engine state for a fresh game and loads the start position
    ///
    /// @return: Ok on success, or the engine error
    /// @side-effects: clears game-associated search state and replaces the position
    fn new_game(&mut self) -> Result<(), EngineError>;

    /// set_position replaces the current position from a base and move history
    ///
    /// @param: base - root position before applying moves
    /// @param: moves - ordered engine moves to apply
    /// @return: Ok on success, or the engine error
    /// @side-effects: replaces the current engine position on success
    fn set_position(&mut self, base: PositionBase, moves: &[Move]) -> Result<(), EngineError>;

    /// play applies a move after resolving it against the current legal moves
    ///
    /// @param: mv - move requested by a caller
    /// @return: Ok on success, or the engine error
    /// @side-effects: updates the current position when the move is legal
    fn play(&mut self, mv: Move) -> Result<(), EngineError>;

    /// search searches the current position within the requested limits
    ///
    /// @param: limits - depth and time constraints for the search
    /// @return: completed search outcome, or the engine error
    /// @side-effects: may modify engine search state
    fn search(&mut self, limits: &SearchLimits) -> Result<SearchOutcome, EngineError>;

    /// `search_nodes` requests a strict positive node budget. Engines without
    /// this capability report an error instead of ignoring the constraint.
    ///
    /// @param: limits - additional depth and time constraints
    /// @param: budget - cumulative node limit across all iterations
    /// @return: legal fallback or completed result, or a capability error
    /// @side-effects: may modify search state and the transposition table
    fn search_nodes(
        &mut self,
        limits: &SearchLimits,
        budget: NonZeroU64,
    ) -> Result<NodeSearchOutcome, EngineError> {
        let _ = (limits, budget);
        Err(EngineError::NodeBudgetUnsupported)
    }

    /// has_legal_moves reports whether the side to move has any legal reply
    ///
    /// @return: true when at least one legal move exists
    fn has_legal_moves(&self) -> bool;
}

/// `PositionProvider` exposes an owned view of an engine's current position
///
/// Presentation adapters that render a board can require this capability
/// without making position inspection part of every engine integration.
///
/// @trait
pub trait PositionProvider {
    /// position returns an owned snapshot of the current position
    ///
    /// @return: current position snapshot
    fn position(&self) -> PositionSnapshot;
}

/// `NodeSearchOutcome` retains optional completed-iteration metadata.
/// The best move can be a legal fallback when no iteration completed.
/// Nodes and elapsed time include work from interrupted iterations.
///
/// @type
#[derive(Clone, Debug)]
pub struct NodeSearchOutcome {
    pub best_move: Option<Move>,
    pub completed: Option<SearchOutcome>,
    pub nodes: u64,
    pub elapsed: Duration,
}

impl From<SearchOutcome> for NodeSearchOutcome {
    /// @impl: From::from
    fn from(result: SearchOutcome) -> Self {
        Self {
            best_move: result.best_move,
            nodes: result.nodes,
            elapsed: result.elapsed,
            completed: Some(result),
        }
    }
}
