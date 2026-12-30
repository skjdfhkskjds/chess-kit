use std::collections::BTreeSet;
use std::io::{self, Write};

use chess_kit_primitives::{Move, SearchDepth};

use crate::{GameReferee, Opening, OpeningSchedule, Referee, ScheduledGame};

/// `DefaultOpeningSchedule` validates suites and samples without replacement.
///
/// @type
#[derive(Default)]
pub struct DefaultOpeningSchedule;

impl OpeningSchedule for DefaultOpeningSchedule {
    /// @impl: OpeningSchedule::schedule
    fn schedule(
        &self,
        development: &[Opening],
        reserved: &[Opening],
        games: usize,
        seed: u64,
        depth: SearchDepth,
    ) -> Result<Vec<ScheduledGame>, String> {
        if games == 0 || !games.is_multiple_of(2) || games / 2 > development.len() {
            return Err("request must contain complete available opening pairs".into());
        }

        let mut identities = Vec::new();
        let mut ids = BTreeSet::new();
        for opening in development.iter().chain(reserved) {
            if opening.id.trim().is_empty()
                || opening.id.contains(['\t', '\n', '\r'])
                || !ids.insert(&opening.id)
            {
                return Err("opening IDs must be nonempty, unique and single-line".into());
            }
            let referee = Referee::from_fen(&opening.fen, &opening.moves)?;
            if referee.termination().is_some() {
                return Err("opening is terminal".into());
            }
            let key = referee.identity();
            if identities.contains(&key) {
                return Err("duplicate position within or between suites".into());
            }
            identities.push(key);
        }

        let mut order: Vec<usize> = (0..development.len()).collect();
        let mut state = seed;
        for i in (1..order.len()).rev() {
            let bound = (i + 1) as u64;
            let threshold = bound.wrapping_neg() % bound;
            let sample = loop {
                state = state.wrapping_add(0x9e3779b97f4a7c15);
                let mut z = state;
                z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
                let value = z ^ (z >> 31);
                if value >= threshold {
                    break (value % bound) as usize;
                }
            };
            order.swap(i, sample);
        }

        Ok(order
            .into_iter()
            .take(games / 2)
            .enumerate()
            .flat_map(|(pair, index)| {
                [false, true].map(|candidate_white| ScheduledGame {
                    pair_id: pair as u64,
                    opening_index: index,
                    opening: development[index].clone(),
                    candidate_white,
                    depth,
                })
            })
            .collect())
    }
}

/// `parse_openings` reads id, FEN and optional coordinate move prefix separated by tabs.
///
/// @param: text - UTF-8 suite contents
/// @return: validated syntax records; scheduling checks cross-record identity
pub fn parse_openings(text: &str) -> Result<Vec<Opening>, String> {
    text.lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .map(|line| {
            let fields: Vec<_> = line.split('\t').collect();
            if fields.len() != 3 || fields[0].is_empty() {
                return Err("expected id, FEN and moves separated by tabs".into());
            }
            let mut referee = Referee::from_fen(fields[1], &[])?;
            let mut moves: Vec<Move> = Vec::new();
            for token in fields[2].split_whitespace() {
                let mv = referee
                    .legal_moves()
                    .as_slice()
                    .iter()
                    .copied()
                    .find(|mv| mv.to_string() == token)
                    .ok_or("illegal opening move")?;
                referee.play(mv)?;
                moves.push(mv);
            }
            Ok(Opening {
                id: fields[0].into(),
                fen: fields[1].into(),
                moves,
            })
        })
        .collect()
}

/// `write_schedule` saves the realized order with complete opening records.
///
/// @param: games - schedule in its execution order
/// @param: output - destination for the versioned TSV record
/// @return: any output error
/// @side-effects: writes the complete realized schedule to output
pub fn write_schedule(games: &[ScheduledGame], output: &mut impl Write) -> io::Result<()> {
    writeln!(output, "# chess-kit-schedule-v1")?;
    for game in games {
        writeln!(
            output,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}",
            game.pair_id,
            game.opening_index,
            game.candidate_white,
            game.depth.get(),
            game.opening.id,
            game.opening.fen,
            game.opening
                .moves
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(" ")
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suites_are_disjoint_reproducible_and_color_balanced() {
        let development = parse_openings(include_str!(
            "../../../../benchmarks/openings/development-v1.tsv"
        ))
        .unwrap();
        let reserved = parse_openings(include_str!(
            "../../../../benchmarks/openings/reserved-v1.tsv"
        ))
        .unwrap();
        let depth = SearchDepth::new(2).unwrap();
        let first = DefaultOpeningSchedule
            .schedule(&development, &reserved, 8, 42, depth)
            .unwrap();
        let second = DefaultOpeningSchedule
            .schedule(&development, &reserved, 8, 42, depth)
            .unwrap();
        assert_eq!(
            first.iter().map(|g| g.opening_index).collect::<Vec<_>>(),
            second.iter().map(|g| g.opening_index).collect::<Vec<_>>()
        );
        assert_eq!(
            first.iter().map(|g| g.opening_index).collect::<Vec<_>>(),
            [2, 2, 0, 0, 3, 3, 1, 1]
        );
        let mut persisted = Vec::new();
        write_schedule(&first, &mut persisted).unwrap();
        let text = String::from_utf8(persisted).unwrap();
        for (line, game) in text.lines().skip(1).zip(&first) {
            let fields: Vec<_> = line.split('\t').collect();
            assert_eq!(fields[0], game.pair_id.to_string());
            assert_eq!(fields[1], game.opening_index.to_string());
            assert_eq!(fields[4], game.opening.id);
            assert_eq!(fields[5], game.opening.fen);
            assert_eq!(
                fields[6],
                game.opening
                    .moves
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
        for pair in first.chunks_exact(2) {
            assert_eq!(pair[0].pair_id, pair[1].pair_id);
            assert_eq!(pair[0].opening_index, pair[1].opening_index);
            assert_ne!(pair[0].candidate_white, pair[1].candidate_white);
        }
        assert!(
            DefaultOpeningSchedule
                .schedule(&development, &reserved, 3, 42, depth)
                .is_err()
        );
        assert!(
            DefaultOpeningSchedule
                .schedule(&development, &reserved, 10, 42, depth)
                .is_err()
        );
        assert!(
            DefaultOpeningSchedule
                .schedule(&development, &development, 2, 42, depth)
                .is_err()
        );
        assert!(parse_openings("bad").is_err());
    }

    #[test]
    fn invalid_terminal_and_duplicate_positions_are_rejected() {
        const FEN: &str = "4k3/8/8/8/8/8/8/R3K3 w - - 0 1";
        let depth = SearchDepth::new(1).unwrap();
        for text in [
            "bad",
            "a\tnot fen\t",
            "a\t4k3/8/8/8/8/8/8/R3K3 w - - 0 1\ta1a8 a8a1",
        ] {
            assert!(parse_openings(text).is_err());
        }
        let terminal = parse_openings("mate\t7k/6Q1/5K2/8/8/8/8/8 b - - 100 1\t").unwrap();
        assert!(
            DefaultOpeningSchedule
                .schedule(&terminal, &[], 2, 0, depth)
                .is_err()
        );
        let a = parse_openings(&format!("a\t{FEN}\t")).unwrap();
        let b = parse_openings("b\t4k3/8/8/8/8/8/8/R3K3 w - - 17 10\t").unwrap();
        assert!(
            DefaultOpeningSchedule
                .schedule(&a, &b, 2, 0, depth)
                .is_err()
        );
        let mut duplicates = a.clone();
        duplicates.extend(b);
        assert!(
            DefaultOpeningSchedule
                .schedule(&duplicates, &[], 2, 0, depth)
                .is_err()
        );
    }
    #[test]
    fn inline_fixture_checks_ids_and_preserves_small_pair_order() {
        let a = parse_openings("rook\t4k3/8/8/8/8/8/8/R3K3 w - - 0 1\t").unwrap();
        let depth = SearchDepth::new(1).unwrap();
        let games = DefaultOpeningSchedule
            .schedule(&a, &[], 2, 7, depth)
            .unwrap();
        assert_eq!(games.len(), 2);
        assert_eq!(games[0].opening.id, "rook");
        assert!(!games[0].candidate_white && games[1].candidate_white);
        let mut reserved = parse_openings("rook\t4k3/8/8/8/8/8/8/3QK3 w - - 0 1\t").unwrap();
        assert!(
            DefaultOpeningSchedule
                .schedule(&a, &reserved, 2, 7, depth)
                .is_err()
        );
        reserved[0].id = " ".into();
        assert!(
            DefaultOpeningSchedule
                .schedule(&a, &reserved, 2, 7, depth)
                .is_err()
        );
    }
}
