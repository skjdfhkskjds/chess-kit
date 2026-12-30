use std::env::current_exe;
use std::hint::black_box;

use std::time::Instant;

use chess_kit_attack_table::DefaultAttackTable;
use chess_kit_bench::{BUILD, cpu_model, file_digest};
use chess_kit_engine::{Engine, EngineConfig, EngineSession, PositionBase, SearchLimits};
use chess_kit_eval::{Accumulator, DefaultAccumulator, EvalState, NoOpEvalState, PSQTEvalState};
use chess_kit_movegen::{DefaultMoveGenerator, MoveGenerator};
use chess_kit_position::{DefaultPosition, Fen, PositionMoves, Setup};
use chess_kit_primitives::{MoveList, SearchDepth};
use sha2::{Digest, Sha256};

const SUITE: &str = include_str!("../../../../benchmarks/performance/v1.txt");

fn measure(mut operation: impl FnMut() -> u64, repetitions: usize) {
    for _ in 0..10 {
        black_box(operation());
    }

    let mut checksum = 0u64;
    let mut samples = Vec::new();
    for _ in 0..repetitions {
        let start = Instant::now();
        for _ in 0..100 {
            checksum = checksum.wrapping_add(black_box(operation()));
        }
        samples.push(start.elapsed().as_nanos() as f64 / 100.0);
    }

    samples.sort_by(f64::total_cmp);
    println!(
        "ns/op min={} median={} max={} checksum={checksum}",
        samples[0],
        samples[samples.len() / 2],
        samples[samples.len() - 1]
    );
}

fn evaluator<EvalT: EvalState>(name: &str) {
    for fen in SUITE.lines() {
        let mut position =
            DefaultPosition::<DefaultAttackTable>::from(Setup::from(Fen::try_from(fen).unwrap()));
        let generator = DefaultMoveGenerator::<DefaultAttackTable>::new();
        let mut accumulator = DefaultAccumulator::<EvalT>::new();
        accumulator.push(EvalT::from_position(&position));
        let mut line = Vec::new();

        // Derive the same short legal line for both evaluators, independent of
        // their scores. Generate moves and verify parity outside the timer.
        for ply in 0..8 {
            let mut moves = MoveList::new();
            generator.generate_legal_moves(&position, &mut moves);
            if moves.as_slice().is_empty() {
                break;
            }

            let mv = moves.as_slice()[ply % moves.as_slice().len()];
            accumulator.push_next().apply(position.play_unchecked(mv));
            assert_eq!(
                accumulator.latest_mut().score(),
                EvalT::from_position(&position).score()
            );
            line.push(mv);
        }
        assert!(!line.is_empty());
        for &mv in line.iter().rev() {
            position.undo(mv);
            accumulator.pop();
            assert_eq!(
                accumulator.latest_mut().score(),
                EvalT::from_position(&position).score()
            );
        }

        println!("evaluator={name} fen={fen} reconstruction");
        measure(
            || EvalT::from_position(black_box(&position)).score() as u64,
            21,
        );
        println!(
            "evaluator={name} fen={fen} apply_score_restore plies={} unit=line",
            line.len()
        );
        measure(
            || {
                let mut checksum = 0_u64;
                for &mv in &line {
                    let next = accumulator.push_next();
                    next.apply(black_box(position.play_unchecked(mv)));
                    checksum = checksum.rotate_left(7) ^ black_box(next.score() as u64);
                }
                for &mv in line.iter().rev() {
                    accumulator.pop();
                    position.undo(mv);
                }
                black_box(accumulator.latest());
                checksum
            },
            21,
        );

        let mut engine = EngineSession::<EvalT>::new(EngineConfig::new(1)).unwrap();
        let mut times = Vec::new();
        for sample in 0..6 {
            engine.new_game().unwrap();
            engine
                .set_position(PositionBase::Fen(fen.into()), &[])
                .unwrap();
            let start = Instant::now();
            let outcome = engine
                .search(&SearchLimits::depth(SearchDepth::new(3).unwrap()))
                .unwrap();
            let elapsed = start.elapsed();
            if sample > 0 {
                times.push(elapsed.as_nanos());
                println!(
                    "search evaluator={name} depth=3 hash_mb=1 state=fresh sample={sample} nodes={} elapsed_ns={} nps={} checksum={:?}/{}",
                    outcome.nodes,
                    elapsed.as_nanos(),
                    outcome.nodes as f64 / elapsed.as_secs_f64(),
                    outcome.best_move,
                    outcome.score
                );
            }
        }
        times.sort_unstable();
        println!(
            "search_ns min={} median={} max={}",
            times[0], times[2], times[4]
        );
    }
}

fn main() {
    if cfg!(debug_assertions) {
        panic!("run with cargo bench");
    }
    let binary = file_digest(&current_exe().unwrap()).unwrap();
    let cpu = cpu_model().expect("hardware metadata");
    println!("{BUILD} executable_sha256={binary} cpu={cpu:?}");
    println!(
        "suite=performance-v1 suite_sha256={:x}",
        Sha256::digest(SUITE.as_bytes())
    );
    evaluator::<PSQTEvalState>("psqt");
    evaluator::<NoOpEvalState>("noop");
}
