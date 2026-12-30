use std::collections::{BTreeMap, BTreeSet};
use std::{env, fs, process::ExitCode};

use chess_kit_attack_table::DefaultAttackTable;
use chess_kit_eval::{EvalState, NoOpEvalState, PSQTEvalState};
use chess_kit_position::{DefaultPosition, Fen, Setup};
use chess_kit_primitives::Sides;

const HEADER: &str = "split\tgame\tphase\ttheme\tresult\treference\tfen";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Reference {
    Missing,
    Cp(f64),
    Mate(f64),
}

fn reference(field: &str, turn: Sides) -> Result<Reference, String> {
    if field == "-" {
        return Ok(Reference::Missing);
    }

    let (kind, value) = field.split_once(':').ok_or("expected cp:N or mate:N")?;
    let value = f64::from(
        value
            .parse::<i32>()
            .map_err(|_| "invalid reference value")?,
    );
    let white = if turn == Sides::White { value } else { -value };
    match kind {
        "cp" => Ok(Reference::Cp(white)),
        "mate" if white != 0.0 => Ok(Reference::Mate(white.signum())),
        _ => Err("invalid reference kind or zero mate distance".into()),
    }
}

struct Sample<'a> {
    phase: &'a str,
    theme: &'a str,
    outcome: f64,
    reference: Reference,
    setup: Setup,
}

impl Sample<'_> {
    fn score<E: EvalState>(&self) -> f64 {
        let board = DefaultPosition::<DefaultAttackTable>::from(self.setup.clone());
        f64::from(E::from_position(&board).score())
    }
}

struct Dataset<'a> {
    metadata: &'a str,
    train: Vec<Sample<'a>>,
    test: Vec<Sample<'a>>,
}

fn import(input: &str) -> Result<Dataset<'_>, String> {
    let mut lines = input.lines();
    let metadata = lines.next().ok_or("empty dataset")?;
    let fields: Vec<_> = metadata.split('\t').collect();
    let ["quality-v1", source, license, engine, limits] = fields.as_slice() else {
        return Err("expected quality-v1, source, license, engine and limits".into());
    };
    if [source, license]
        .iter()
        .any(|s| s.trim().is_empty() || **s == "-")
        || engine.trim().is_empty()
        || limits.trim().is_empty()
        || (*engine == "-") != (*limits == "-")
        || lines.next() != Some(HEADER)
    {
        return Err("invalid provenance or column header".into());
    }

    let mut data = Dataset {
        metadata,
        train: Vec::new(),
        test: Vec::new(),
    };
    let mut games = BTreeMap::new();
    let mut positions = BTreeSet::new();

    for (index, line) in lines.enumerate() {
        let number = index + 3;
        let fields: Vec<_> = line.split('\t').collect();
        let [split, game, phase, theme, result, annotation, fen] = fields.as_slice() else {
            return Err(format!("line {number}: expected seven fields"));
        };
        if fields.iter().any(|v| v.trim().is_empty() || v.trim() != *v)
            || [game, phase, theme].contains(&&"-")
        {
            return Err(format!("line {number}: missing or untrimmed field"));
        }

        let rows = match *split {
            "train" => &mut data.train,
            "test" => &mut data.test,
            _ => return Err(format!("line {number}: invalid split")),
        };
        let outcome = match *result {
            "1-0" => 1.0,
            "0-1" => 0.0,
            "1/2-1/2" => 0.5,
            _ => return Err(format!("line {number}: missing or invalid game result")),
        };
        let identity = (*split, *result);
        if games
            .insert(*game, identity)
            .is_some_and(|prior| prior != identity)
        {
            return Err(format!(
                "line {number}: game {game} changed split or result"
            ));
        }

        let setup = Setup::from(Fen::try_from(*fen).map_err(|e| format!("line {number}: {e}"))?);
        // Static evaluators can ignore clocks, castling rights and en passant.
        // Reject repeated piece placements even when FEN metadata differs.
        if !positions.insert(*setup.pieces()) {
            return Err(format!("line {number}: duplicate position"));
        }
        let reference = reference(annotation, setup.side_to_move())
            .map_err(|e| format!("line {number}: {e}"))?;
        if reference != Reference::Missing && *engine == "-" {
            return Err(format!(
                "line {number}: annotation requires engine and limits"
            ));
        }

        rows.push(Sample {
            phase,
            theme,
            outcome,
            reference,
            setup,
        });
    }

    if data.train.is_empty() || data.test.is_empty() {
        return Err("both train and test splits are required".into());
    }
    Ok(data)
}

fn expected(score: f64, k: f64) -> f64 {
    1.0 / (1.0 + 10.0_f64.powf(-k * score / 400.0))
}

fn calibrate(train: &[Sample<'_>]) -> f64 {
    let scores: Vec<_> = train
        .iter()
        .map(|row| (row.score::<PSQTEvalState>(), row.outcome))
        .collect();
    let loss = |step: i32| {
        scores
            .iter()
            .map(|&(score, outcome)| (expected(score, f64::from(step) / 100.0) - outcome).powi(2))
            .sum::<f64>()
    };

    let best = (1..=400)
        .min_by(|a, b| loss(*a).total_cmp(&loss(*b)))
        .expect("nonempty calibration grid");
    f64::from(best) / 100.0
}

#[derive(Default)]
struct Metrics {
    count: usize,
    squared_error: f64,
    cp_count: usize,
    absolute_error: f64,
    mates: usize,
    correct_mates: usize,
}

impl Metrics {
    fn observe(&mut self, row: &Sample<'_>, score: f64, k: f64) {
        self.count += 1;
        self.squared_error += (expected(score, k) - row.outcome).powi(2);
        match row.reference {
            Reference::Missing => {}
            Reference::Cp(cp) => {
                self.cp_count += 1;
                self.absolute_error += (score - cp).abs();
            }
            Reference::Mate(sign) => {
                self.mates += 1;
                self.correct_mates += usize::from(score * sign > 0.0);
            }
        }
    }
}

fn report<E: EvalState>(name: &str, test: &[Sample<'_>], k: f64) {
    let mut groups = BTreeMap::new();
    for row in test {
        let score = row.score::<E>();
        for group in [("all", "-"), ("phase", row.phase), ("theme", row.theme)] {
            groups
                .entry(group)
                .or_insert_with(Metrics::default)
                .observe(row, score, k);
        }
    }

    for ((group, category), m) in groups {
        let mse = m.squared_error / m.count as f64;
        let mae = if m.cp_count == 0 {
            "-".to_string()
        } else {
            format!("{:.3}", m.absolute_error / m.cp_count as f64)
        };
        println!(
            "{name}\t{group}\t{category}\t{}\t{mse:.6}\t{}\t{mae}\t{}\t{}",
            m.count, m.cp_count, m.correct_mates, m.mates
        );
    }
}

fn run() -> Result<(), String> {
    let args: Vec<_> = env::args().skip(1).collect();
    let usage = "usage: quality calibrate FILE | quality score FILE K";
    let path = args.get(1).ok_or(usage)?;
    let input = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let dataset = import(&input)?;

    match args.as_slice() {
        [cmd, _] if cmd == "calibrate" => println!("{:.2}", calibrate(&dataset.train)),
        [cmd, _, scale] if cmd == "score" => {
            let k = scale.parse::<f64>().map_err(|_| usage)?;
            if !(0.01..=4.0).contains(&k) {
                return Err("K must be between 0.01 and 4".into());
            }

            println!(
                "# {}\ttrain={}\ttest={}\tk={k}",
                dataset.metadata,
                dataset.train.len(),
                dataset.test.len()
            );
            println!("evaluator\tgroup\tcategory\tn\tmse\tcp_n\tcp_mae\tmate_sign_correct\tmate_n");
            report::<PSQTEvalState>("psqt", &dataset.test, k);
            report::<NoOpEvalState>("noop", &dataset.test, k);
        }
        _ => return Err(usage.into()),
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../../../../../benchmarks/quality/sample-v1.tsv");

    #[test]
    fn outcomes_are_white_relative_and_mates_are_separate() {
        let dataset = import(FIXTURE).unwrap();
        let mut m = Metrics::default();
        for row in &dataset.test {
            m.observe(row, row.score::<NoOpEvalState>(), 1.0);
        }
        assert_eq!(m.count, 3);
        assert_eq!(m.squared_error / m.count as f64, (0.25 + 0.25 + 0.0) / 3.0);
        assert!(dataset.test[0].score::<PSQTEvalState>() > 0.0);
        assert_eq!(
            reference("cp:23", Sides::Black).unwrap(),
            Reference::Cp(-23.0)
        );
        assert_eq!(
            reference("mate:-2", Sides::Black).unwrap(),
            Reference::Mate(1.0)
        );
        assert!(reference("mate:0", Sides::White).is_err());

        let annotated = FIXTURE
            .replace("CC0-1.0\t-\t-", "CC0-1.0\tdemo-v1\tdepth=6")
            .replace(
                "1-0\t-\t4k3/8/8/8/8/8/8/3QK3",
                "1-0\tmate:-3\t4k3/8/8/8/8/8/8/3QK3",
            )
            .replace("0-1\t-\t6k1", "0-1\tcp:-500\t6k1");
        let annotated = import(&annotated).unwrap();
        let mut m = Metrics::default();
        m.observe(&annotated.test[0], 700.0, 1.0);
        m.observe(&annotated.test[1], -450.0, 1.0);
        assert_eq!(
            (m.cp_count, m.absolute_error, m.correct_mates, m.mates),
            (1, 50.0, 1, 1)
        );
    }

    #[test]
    fn rejects_leaks_incomplete_labels_and_unpinned_references() {
        for input in [
            FIXTURE.replace("test\te", "test\ta"),
            FIXTURE
                .replace("3QK3 b - - 0 1", "4K3 b - - 1 4")
                .replace("4k3/8/8/8/8/8/8/4K3", "4k3/8/8/8/4P3/8/8/4K3"),
            FIXTURE.replace("1-0", "*"),
            FIXTURE.replace("1-0\t-", "1-0\tcp:200"),
            FIXTURE.replace("test\t", "train\t"),
        ] {
            assert!(import(&input).is_err(), "{input}");
        }
    }

    #[test]
    fn changing_test_outcomes_cannot_change_the_scale() {
        let original = import(FIXTURE).unwrap();
        let changed = FIXTURE.replace("queen\t1-0", "queen\t0-1");
        assert_eq!(
            calibrate(&original.train),
            calibrate(&import(&changed).unwrap().train)
        );
        assert!((expected(400.0, 1.0) - 10.0 / 11.0).abs() < 1e-12);
    }
}
