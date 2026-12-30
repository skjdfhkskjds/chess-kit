use crate::{Outcome, SequentialTest};

/// `SequentialConfig` predeclares logistic Elo hypotheses and Wald errors.
///
/// @type
#[derive(Clone, Copy, Debug)]
pub struct SequentialConfig {
    pub elo0: f64,
    pub elo1: f64,
    pub alpha: f64,
    pub beta: f64,
    pub maximum_pairs: u64,
}

/// `SequentialDecision` distinguishes evidence from exhausted budgets.
///
/// @type
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SequentialDecision {
    Continue,
    SupportNull,
    SupportAlternative,
    Inconclusive,
    Invalid,
}

/// `SequentialSnapshot` records the complete likelihood path at one pair.
///
/// @type
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SequentialSnapshot {
    pub counts: [u64; 5],
    pub llr: f64,
    pub lower: f64,
    pub upper: f64,
    pub decision: SequentialDecision,
}

/// `DefaultSequentialTest` uses logistic pentanomial model `logistic-penta-v1`.
///
/// Each score bin receives 0.001 pseudo-observations. Wald error rates are
/// nominal for this composite likelihood model and require empirical calibration.
/// See the crate README for the exact likelihood and numerical conventions.
///
/// @type
pub struct DefaultSequentialTest {
    config: SequentialConfig,
    snapshot: SequentialSnapshot,
}

impl DefaultSequentialTest {
    /// `new` rejects nonfinite or unordered hypotheses and invalid error rates.
    ///
    /// @param: config - hypotheses, error rates and pair cap
    /// @return: empty test or a configuration error
    pub fn new(config: SequentialConfig) -> Result<Self, &'static str> {
        if !config.elo0.is_finite()
            || !config.elo1.is_finite()
            || config.elo0 >= config.elo1
            || config.maximum_pairs == 0
            || !(0.0..0.5).contains(&config.alpha)
            || config.alpha == 0.0
            || !(0.0..0.5).contains(&config.beta)
            || config.beta == 0.0
            || [config.elo0, config.elo1].into_iter().any(|e| {
                let p = expected(e);
                !(1e-9..1.0 - 1e-9).contains(&p)
            })
        {
            return Err("invalid sequential configuration");
        }

        Ok(Self {
            config,
            snapshot: SequentialSnapshot {
                counts: [0; 5],
                llr: 0.0,
                lower: config.beta.ln() - (-config.alpha).ln_1p(),
                upper: (-config.beta).ln_1p() - config.alpha.ln(),
                decision: SequentialDecision::Continue,
            },
        })
    }
}

fn expected(elo: f64) -> f64 {
    1.0 / (1.0 + 10f64.powf(-elo / 400.0))
}

// A fixed 0.001 pseudo-count in every bin keeps the model interior. Solve the constrained
// multinomial likelihood score equation by monotone bisection.
fn likelihood(counts: [u64; 5], mean: f64) -> f64 {
    let weights = counts.map(|n| n as f64 + 0.001);
    let total: f64 = weights.iter().sum();
    let mut low = -1.0 / (1.0 - mean) + 1e-12;
    let mut high = 1.0 / mean - 1e-12;
    for _ in 0..64 {
        let lambda = (low + high) * 0.5;
        let derivative: f64 = weights
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let delta = i as f64 / 4.0 - mean;
                w * delta / (1.0 + lambda * delta)
            })
            .sum();
        if derivative > 0.0 {
            low = lambda;
        } else {
            high = lambda;
        }
    }
    let lambda = (low + high) * 0.5;
    weights
        .iter()
        .enumerate()
        .map(|(i, w)| w * (w / total / (1.0 + lambda * (i as f64 / 4.0 - mean))).ln())
        .sum()
}

impl SequentialTest for DefaultSequentialTest {
    /// @impl: SequentialTest::invalidate
    fn invalidate(&mut self) -> SequentialSnapshot {
        if self.snapshot.decision == SequentialDecision::Continue {
            self.snapshot.decision = SequentialDecision::Invalid;
        }

        self.snapshot
    }

    /// @impl: SequentialTest::observe_pair
    fn observe_pair(&mut self, white: Outcome, black: Outcome) -> SequentialSnapshot {
        if self.snapshot.decision != SequentialDecision::Continue {
            return self.snapshot;
        }

        self.snapshot.counts[white.points() + black.points()] += 1;
        self.snapshot.llr = likelihood(self.snapshot.counts, expected(self.config.elo1))
            - likelihood(self.snapshot.counts, expected(self.config.elo0));
        self.snapshot.decision = if self.snapshot.llr >= self.snapshot.upper {
            SequentialDecision::SupportAlternative
        } else if self.snapshot.llr <= self.snapshot.lower {
            SequentialDecision::SupportNull
        } else if self.snapshot.counts.iter().sum::<u64>() >= self.config.maximum_pairs {
            SequentialDecision::Inconclusive
        } else {
            SequentialDecision::Continue
        };
        self.snapshot
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundaries_and_caps_freeze() {
        for result in [Outcome::Win, Outcome::Loss, Outcome::Draw] {
            let mut test = DefaultSequentialTest::new(SequentialConfig {
                elo0: 0.0,
                elo1: 10.0,
                alpha: 0.05,
                beta: 0.05,
                maximum_pairs: 10000,
            })
            .unwrap();
            let mut snapshot = test.observe_pair(result, result);
            while snapshot.decision == SequentialDecision::Continue {
                snapshot = test.observe_pair(result, result);
            }
            assert_eq!(snapshot, test.observe_pair(Outcome::Win, Outcome::Loss));
            assert!(snapshot.llr.is_finite());
            assert_eq!(
                snapshot.decision,
                match result {
                    Outcome::Win => SequentialDecision::SupportAlternative,
                    Outcome::Loss => SequentialDecision::SupportNull,
                    Outcome::Draw => SequentialDecision::SupportNull,
                }
            );
        }
    }
}

#[cfg(test)]
mod calibration_tests {
    use std::array::from_fn;

    use super::*;
    use crate::SplitMix64;

    fn config() -> SequentialConfig {
        SequentialConfig {
            elo0: 0.0,
            elo1: 10.0,
            alpha: 0.05,
            beta: 0.05,
            maximum_pairs: 20_000,
        }
    }

    #[test]
    fn validates_parameters_caps_and_failures() {
        let c = config();
        for bad in [
            SequentialConfig {
                elo0: f64::NAN,
                ..c
            },
            SequentialConfig {
                elo1: f64::INFINITY,
                ..c
            },
            SequentialConfig { elo1: 0.0, ..c },
            SequentialConfig { alpha: 0.0, ..c },
            SequentialConfig { beta: 0.5, ..c },
            SequentialConfig {
                alpha: f64::NAN,
                ..c
            },
            SequentialConfig {
                maximum_pairs: 0,
                ..c
            },
            SequentialConfig {
                elo1: 100_000.0,
                ..c
            },
        ] {
            assert!(DefaultSequentialTest::new(bad).is_err());
        }

        let mut test = DefaultSequentialTest::new(SequentialConfig {
            maximum_pairs: 1,
            ..c
        })
        .unwrap();
        let snapshot = test.observe_pair(Outcome::Win, Outcome::Loss);
        assert_eq!(snapshot.decision, SequentialDecision::Inconclusive);
        assert_eq!(snapshot, test.observe_pair(Outcome::Win, Outcome::Win));

        let mut failed = DefaultSequentialTest::new(c).unwrap();
        assert_eq!(failed.invalidate().decision, SequentialDecision::Invalid);
        assert_eq!(
            failed.observe_pair(Outcome::Win, Outcome::Win).counts,
            [0; 5]
        );
    }

    #[test]
    fn mirrored_hypotheses_negate_likelihood_and_swap_boundaries() {
        let c = config();
        let counts = [3, 9, 21, 15, 5];
        let reversed = [5, 15, 21, 9, 3];
        let llr = likelihood(counts, expected(c.elo1)) - likelihood(counts, expected(c.elo0));
        let reverse_llr =
            likelihood(reversed, expected(-c.elo0)) - likelihood(reversed, expected(-c.elo1));
        assert!((llr + reverse_llr).abs() < 1e-10);
    }

    #[test]
    fn decimal_reference_likelihoods_match() {
        for line in include_str!("../fixtures/logistic-penta-v1.csv")
            .lines()
            .skip(1)
        {
            let fields: Vec<&str> = line.split(',').collect();
            let counts = from_fn(|i| fields[i].parse::<u64>().unwrap());
            let elo0 = fields[5].parse().unwrap();
            let elo1 = fields[6].parse().unwrap();
            let reference = fields[7].parse::<f64>().unwrap();
            let actual = likelihood(counts, expected(elo1)) - likelihood(counts, expected(elo0));
            assert!((actual - reference).abs() < 1e-8, "{line}: {actual}");
        }
    }

    fn simulate(elo: f64, elo1: f64, cap: u64, runs: u64, draw: f64) -> [u64; 3] {
        let mean = expected(elo);
        let win = mean - draw * 0.5;
        let mut rng = SplitMix64(0x51e7);
        let mut outcomes = [0; 3];
        for _ in 0..runs {
            let mut test = DefaultSequentialTest::new(SequentialConfig {
                elo1,
                maximum_pairs: cap,
                ..config()
            })
            .unwrap();
            loop {
                let pair = from_fn::<_, 2, _>(|_| {
                    let x = (rng.next() >> 11) as f64 / ((1u64 << 53) as f64);
                    if x < win {
                        Outcome::Win
                    } else if x < win + draw {
                        Outcome::Draw
                    } else {
                        Outcome::Loss
                    }
                });
                match test.observe_pair(pair[0], pair[1]).decision {
                    SequentialDecision::SupportNull => {
                        outcomes[0] += 1;
                        break;
                    }
                    SequentialDecision::SupportAlternative => {
                        outcomes[1] += 1;
                        break;
                    }
                    SequentialDecision::Inconclusive => {
                        outcomes[2] += 1;
                        break;
                    }
                    SequentialDecision::Continue => {}
                    SequentialDecision::Invalid => panic!(),
                }
            }
        }
        outcomes
    }

    #[test]
    #[ignore = "release calibration experiment"]
    fn seeded_calibration() {
        for (elo1, cap, runs, draw) in [
            (100.0, 2000, 1000, 0.4),
            (10.0, 20_000, 128, 0.6),
            (10.0, 100, 128, 0.6),
        ] {
            for elo in [0.0, elo1] {
                let outcomes = simulate(elo, elo1, cap, runs, draw);
                println!(
                    "model=logistic-penta-v1 seed=0x51e7 elo={elo} elo1={elo1} cap={cap} runs={runs} draw={draw} H0_H1_cap={outcomes:?}"
                );
                let errors = if elo == 0.0 { outcomes[1] } else { outcomes[0] };
                assert!(errors as f64 / runs as f64 <= 0.12);
            }
        }
    }
}
