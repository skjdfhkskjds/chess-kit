mod sequential;

use std::collections::BTreeMap;

pub use sequential::DefaultSequentialTest;

pub use sequential::{SequentialConfig, SequentialDecision, SequentialSnapshot};

/// `SequentialTest` accepts complete candidate-perspective opening pairs.
///
/// @trait
pub trait SequentialTest {
    /// `observe_pair` updates the likelihood and freezes at the first decision.
    ///
    /// @param: white - candidate result as White
    /// @param: black - candidate result as Black
    /// @return: current decision, counts and likelihood
    /// @side-effects: updates the sample until a decision
    fn observe_pair(&mut self, white: Outcome, black: Outcome) -> SequentialSnapshot;

    /// `invalidate` freezes an unfinished run after an infrastructure failure.
    /// A caller must never include incomplete or invalid pairs.
    ///
    /// @return: final snapshot
    /// @side-effects: marks an active test invalid
    fn invalidate(&mut self) -> SequentialSnapshot;
}

/// `Outcome` is a candidate-perspective result.
///
/// @type
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Loss,
    Draw,
    Win,
}

impl Outcome {
    fn points(self) -> usize {
        match self {
            Self::Loss => 0,
            Self::Draw => 1,
            Self::Win => 2,
        }
    }
}

/// `Elo` represents infinite endpoints without nonfinite floating-point values.
///
/// @type
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Elo {
    NegativeInfinity,
    Finite(f64),
    PositiveInfinity,
}

fn elo(p: f64) -> Elo {
    if p == 0.0 {
        Elo::NegativeInfinity
    } else if p == 1.0 {
        Elo::PositiveInfinity
    } else {
        Elo::Finite(400.0 * (p / (1.0 - p)).log10())
    }
}

/// `Estimate` retains counts, intervals and bootstrap metadata.
///
/// @type
#[derive(Clone, Debug, PartialEq)]
pub struct Estimate {
    pub wins: u64,
    pub draws: u64,
    pub losses: u64,
    pub pair_counts: [u64; 5],
    pub score: f64,
    pub elo: Elo,
    pub score_interval: [f64; 2],
    pub elo_interval: [Elo; 2],
    pub seed: u64,
    pub resamples: usize,
    pub small_sample: bool,
    pub degenerate: bool,
}

/// `StatsError` reports input errors without changing stored observations.
///
/// @type
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StatsError {
    DuplicatePair(u64),
    IncompletePair(u64),
    EmptySample,
    TooFewResamples,
}

/// `PairedStats` accepts complete pairs and estimates a fixed sample.
///
/// @trait
pub trait PairedStats {
    /// `observe` stores results in candidate White, candidate Black order.
    ///
    /// @param: id - unique opening pair ID
    /// @param: white - candidate result as White
    /// @param: black - candidate result as Black
    /// @return: error for duplicate or incomplete pair
    fn observe(
        &mut self,
        id: u64,
        white: Option<Outcome>,
        black: Option<Outcome>,
    ) -> Result<(), StatsError>;

    /// `estimate` uses whole-pair percentile bootstrap with nearest-rank quantiles.
    ///
    /// Choose the sample size before play and sample openings independently.
    /// The interval describes variation across openings. Stopping early based
    /// on results invalidates its coverage. Small or constant samples can
    /// produce misleadingly narrow intervals.
    ///
    /// @param: seed - recorded SplitMix64 seed
    /// @param: resamples - at least 100 replications
    /// @return: fixed-sample 95% intervals and counts
    fn estimate(&self, seed: u64, resamples: usize) -> Result<Estimate, StatsError>;
}

/// `DefaultPairedStats` stores pairs in deterministic ID order.
///
/// @type
#[derive(Default)]
pub struct DefaultPairedStats {
    pairs: BTreeMap<u64, [Outcome; 2]>,
}

impl PairedStats for DefaultPairedStats {
    /// @impl: PairedStats::observe
    fn observe(
        &mut self,
        id: u64,
        white: Option<Outcome>,
        black: Option<Outcome>,
    ) -> Result<(), StatsError> {
        if self.pairs.contains_key(&id) {
            return Err(StatsError::DuplicatePair(id));
        }
        let p = [
            white.ok_or(StatsError::IncompletePair(id))?,
            black.ok_or(StatsError::IncompletePair(id))?,
        ];
        self.pairs.insert(id, p);
        Ok(())
    }

    /// @impl: PairedStats::estimate
    fn estimate(&self, seed: u64, resamples: usize) -> Result<Estimate, StatsError> {
        if self.pairs.is_empty() {
            return Err(StatsError::EmptySample);
        }
        if resamples < 100 {
            return Err(StatsError::TooFewResamples);
        }

        let mut counts = [0; 3];
        let mut pair_counts = [0; 5];
        let totals: Vec<usize> = self
            .pairs
            .values()
            .map(|p| {
                for r in p {
                    counts[r.points()] += 1;
                }
                let t = p[0].points() + p[1].points();
                pair_counts[t] += 1;
                t
            })
            .collect();
        let n = totals.len();
        let score = totals.iter().sum::<usize>() as f64 / (4.0 * n as f64);

        let mut rng = SplitMix64(seed);
        let mut samples: Vec<f64> = (0..resamples)
            .map(|_| {
                let sum: usize = (0..n).map(|_| totals[rng.index(n)]).sum();
                sum as f64 / (4.0 * n as f64)
            })
            .collect();

        samples.sort_by(f64::total_cmp);
        let interval = [
            samples[(resamples as f64 * 0.025).ceil() as usize - 1],
            samples[(resamples as f64 * 0.975).ceil() as usize - 1],
        ];

        Ok(Estimate {
            wins: counts[2],
            draws: counts[1],
            losses: counts[0],
            pair_counts,
            score,
            elo: elo(score),
            score_interval: interval,
            elo_interval: [elo(interval[0]), elo(interval[1])],
            seed,
            resamples,
            small_sample: n < 30,
            degenerate: totals.iter().all(|x| *x == totals[0]),
        })
    }
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }

    fn index(&mut self, n: usize) -> usize {
        let b = n as u64;
        let threshold = b.wrapping_neg() % b;
        loop {
            let x = self.next();
            if x >= threshold {
                return (x % b) as usize;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(p: &[[Outcome; 2]]) -> DefaultPairedStats {
        let mut s = DefaultPairedStats::default();
        for (i, p) in p.iter().enumerate() {
            s.observe(i as u64, Some(p[0]), Some(p[1])).unwrap();
        }
        s
    }

    #[test]
    fn rejects_bad_input() {
        let mut s = sample(&[]);
        assert_eq!(s.estimate(0, 100), Err(StatsError::EmptySample));
        assert_eq!(
            s.observe(1, Some(Outcome::Win), None),
            Err(StatsError::IncompletePair(1))
        );
        s.observe(1, Some(Outcome::Win), Some(Outcome::Loss))
            .unwrap();
        assert_eq!(s.observe(1, None, None), Err(StatsError::DuplicatePair(1)));
        assert_eq!(s.estimate(0, 99), Err(StatsError::TooFewResamples));
    }

    #[test]
    fn pairing_changes_interval() {
        use Outcome::{Loss, Win};
        let a = sample(&[[Win, Loss], [Loss, Win]])
            .estimate(42, 1000)
            .unwrap();
        let b = sample(&[[Win, Win], [Loss, Loss]])
            .estimate(42, 1000)
            .unwrap();
        assert_eq!((a.wins, a.losses), (b.wins, b.losses));
        assert_eq!(a.score_interval, [0.5, 0.5]);
        assert_eq!(b.score_interval, [0.0, 1.0]);
        assert_eq!(
            b,
            sample(&[[Win, Win], [Loss, Loss]])
                .estimate(42, 1000)
                .unwrap()
        );
    }

    #[test]
    fn endpoints() {
        for (r, e) in [
            (Outcome::Win, Elo::PositiveInfinity),
            (Outcome::Loss, Elo::NegativeInfinity),
            (Outcome::Draw, Elo::Finite(0.0)),
        ] {
            let s = sample(&[[r, r]]).estimate(7, 100).unwrap();
            assert_eq!(s.elo, e);
            assert!(s.degenerate && s.small_sample);
        }
    }

    #[test]
    fn whole_pair_percentiles_match_exhaustive_reference() {
        use Outcome::{Draw, Loss, Win};

        // Enumerating all 5^5 ordered resamples of [0, 1, 2, 3, 4] gives
        // nearest-rank bounds of 4 and 16 quarter-points out of 20.
        let pairs = [
            [Loss, Loss],
            [Loss, Draw],
            [Draw, Draw],
            [Win, Draw],
            [Win, Win],
        ];
        let result = sample(&pairs).estimate(17, 50_000).unwrap();
        assert_eq!(result.score_interval, [0.2, 0.8]);
        assert_eq!(result.pair_counts, [1; 5]);
        assert_eq!((result.wins, result.draws, result.losses), (3, 4, 3));
        assert_eq!(
            result,
            sample(&pairs.map(|[w, b]| [b, w]))
                .estimate(17, 50_000)
                .unwrap()
        );
        let Elo::Finite(elo) = sample(&[[Win, Draw]]).estimate(1, 100).unwrap().elo else {
            panic!()
        };
        assert!((elo - 190.848501887865).abs() < 1e-10);
    }
}
