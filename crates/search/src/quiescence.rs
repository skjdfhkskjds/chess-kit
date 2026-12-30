use std::time::Instant;

use chess_kit_eval::{Accumulator, EvalState, Score};
use chess_kit_movegen::{MoveGenerationStrategy, MoveGenerator};
use chess_kit_position::{PositionAttacks, PositionMoves, PositionView};
use chess_kit_primitives::{Depth, MoveList, call_as};

use crate::{Negamax, move_ordering};

/// `SearchLimits` tracks node usage against the remaining node and time limits.
pub(crate) struct SearchLimits<'a> {
    nodes: &'a mut u64,
    deadline: Option<Instant>,
    node_limit: Option<u64>,
}

impl<'a> SearchLimits<'a> {
    /// `new` creates quiescence search limits.
    ///
    /// @param: nodes - mutable reference to the search node count
    /// @param: deadline - optional instant at which search should stop
    /// @param: node_limit - optional node cap for this iteration
    /// @return: quiescence search limits
    pub(crate) const fn new(
        nodes: &'a mut u64,
        deadline: Option<Instant>,
        node_limit: Option<u64>,
    ) -> Self {
        Self {
            nodes,
            deadline,
            node_limit,
        }
    }
}

/// search continues through tactical moves until the position is quiet
///
/// @param: position - mutable reference to the current position
/// @param: move_generator - immutable reference to the move generator
/// @param: accumulator - mutable reference to the evaluation accumulator
/// @param: limits - node counter, node cap and deadline
/// @param: ply - distance of the current node from the root
/// @param: alpha - lower bound of the search window
/// @param: beta - upper bound of the search window
/// @return: best score found, or None when interrupted
/// @side-effects: updates the internal node count
pub(crate) fn search<MoveGeneratorT, PositionT, AccumulatorT, EvalStateT>(
    position: &mut PositionT,
    move_generator: &MoveGeneratorT,
    accumulator: &mut AccumulatorT,
    limits: &mut SearchLimits<'_>,
    ply: Depth,
    mut alpha: Score,
    beta: Score,
) -> Option<Score>
where
    MoveGeneratorT: MoveGenerator,
    PositionT: PositionView + PositionAttacks + PositionMoves,
    AccumulatorT: Accumulator<EvalStateT>,
    EvalStateT: EvalState,
{
    if limits
        .node_limit
        .is_some_and(|limit| *limits.nodes >= limit)
    {
        return None;
    }
    if limits
        .deadline
        .is_some_and(|deadline| Instant::now() >= deadline)
    {
        return None;
    }

    *limits.nodes += 1;

    let in_check = position.checkers().not_empty();
    let mut moves = MoveList::new();

    if in_check {
        // Standing pat is not legal while in check, so every legal evasion is
        // part of the quiescence search.
        move_generator.generate_legal_moves(position, &mut moves);
        if moves.is_empty() {
            return Some(-Negamax::CHECKMATE_SCORE + Score::from(ply));
        }
    } else {
        move_generator.generate_moves(position, &mut moves, MoveGenerationStrategy::Capture);
        retain_legal_moves(position, &mut moves);

        // Capture generation cannot distinguish a quiet position from
        // stalemate, so confirm terminal positions when no tactical move exists.
        if moves.is_empty() {
            let mut legal_moves = MoveList::new();
            move_generator.generate_legal_moves(position, &mut legal_moves);
            if legal_moves.is_empty() {
                return Some(0);
            }
        }
    }

    // Depth uses the full i8 range. Stop before incrementing past its maximum
    // in pathological checking sequences.
    if ply == i8::MAX {
        return Some(Negamax::evaluate(position, accumulator));
    }

    let mut best_score = -Negamax::INFINITY;
    if !in_check {
        let stand_pat = Negamax::evaluate(position, accumulator);
        best_score = stand_pat;

        if stand_pat >= beta {
            return Some(stand_pat);
        }
        alpha = alpha.max(stand_pat);
    }

    move_ordering::order_moves(position, &mut moves, None);

    for &mv in &moves {
        let eval = accumulator.push_next();
        let delta = position.play_unchecked(mv);
        eval.apply(delta);

        let child_score = search(
            position,
            move_generator,
            accumulator,
            limits,
            ply + 1,
            -beta,
            -alpha,
        );

        position.undo(mv);
        accumulator.pop();

        let score = -child_score?;

        best_score = best_score.max(score);
        alpha = alpha.max(score);
        if alpha >= beta {
            break;
        }
    }

    Some(best_score)
}

/// retain_legal_moves removes pseudo-legal tactical moves that expose the king
///
/// @param: position - immutable reference to the current position
/// @param: moves - mutable reference to the tactical move list
/// @return: void
/// @side-effects: may remove moves from the move list
fn retain_legal_moves<PositionT>(position: &PositionT, moves: &mut MoveList)
where
    PositionT: PositionView + PositionMoves,
{
    call_as!(position.turn(), |SideT| {
        moves.retain(|mv| position.is_legal_move::<SideT>(*mv))
    });
}
