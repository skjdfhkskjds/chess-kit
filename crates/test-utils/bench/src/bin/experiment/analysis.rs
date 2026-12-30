use chess_kit_stats::{
    DefaultPairedStats, DefaultSequentialTest, Elo, Outcome, PairedStats, SequentialConfig,
    SequentialDecision, SequentialTest,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Profile, Result};

fn decision(value: SequentialDecision) -> &'static str {
    match value {
        SequentialDecision::Continue => "continue",
        SequentialDecision::SupportNull => "support_null",
        SequentialDecision::SupportAlternative => "support_alternative",
        SequentialDecision::Inconclusive => "inconclusive",
        SequentialDecision::Invalid => "invalid",
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SprtProfile {
    elo0: f64,
    elo1: f64,
    alpha: f64,
    beta: f64,
    maximum_pairs: u64,
}

fn elo(estimate: Elo) -> Value {
    match estimate {
        Elo::Finite(n) => json!(n),
        Elo::NegativeInfinity => json!("-inf"),
        Elo::PositiveInfinity => json!("+inf"),
    }
}

pub(super) struct Analysis {
    stats: DefaultPairedStats,
    sequential: Option<DefaultSequentialTest>,
    path: Vec<Value>,
    games: usize,
    stopped: bool,
}

impl Analysis {
    pub(super) fn new(p: &Profile) -> Result<Self> {
        let sequential = p
            .sprt
            .as_ref()
            .map(|s| {
                if s.maximum_pairs != (p.games / 2) as u64 {
                    return Err("SPRT pair cap must equal schedule size".to_string());
                }
                DefaultSequentialTest::new(SequentialConfig {
                    elo0: s.elo0,
                    elo1: s.elo1,
                    alpha: s.alpha,
                    beta: s.beta,
                    maximum_pairs: s.maximum_pairs,
                })
                .map_err(String::from)
            })
            .transpose()?;
        Ok(Self {
            stats: DefaultPairedStats::default(),
            sequential,
            path: Vec::new(),
            games: 0,
            stopped: false,
        })
    }

    pub(super) fn stopped(&self) -> bool {
        self.stopped
    }

    pub(super) fn games(&self) -> usize {
        self.games
    }

    pub(super) fn add(&mut self, id: u64, [white, black]: [Outcome; 2]) -> Result<()> {
        if self.stopped {
            return Err("observation after sequential stop".into());
        }
        self.stats
            .observe(id, Some(white), Some(black))
            .map_err(|e| format!("{e:?}"))?;
        self.games += 2;
        if let Some(test) = self.sequential.as_mut() {
            let snapshot = test.observe_pair(white, black);
            self.stopped = snapshot.decision != SequentialDecision::Continue;
            self.path.push(json!({
                "pair_id": id,
                "counts": snapshot.counts,
                "llr": snapshot.llr,
                "lower": snapshot.lower,
                "upper": snapshot.upper,
                "decision": decision(snapshot.decision)
            }));
        }
        Ok(())
    }

    pub(super) fn summary(&self, p: &Profile) -> Result<Value> {
        if self.sequential.is_some() {
            if !self.stopped {
                return Err("unfinished sequential experiment".into());
            }
            return Ok(json!({
                "model": "logistic-penta-v1",
                "games": self.games,
                "path": self.path,
                "decision": self.path.last().ok_or("no pairs")?["decision"]
            }));
        }
        let m = self
            .stats
            .estimate(p.seed, 2000)
            .map_err(|e| format!("{e:?}"))?;
        if m.wins + m.draws + m.losses != p.games as u64 {
            return Err("incomplete sample".into());
        }
        Ok(
            json!({"wins":m.wins,"draws":m.draws,"losses":m.losses,"pairs":m.pair_counts,
            "score":m.score,"elo":elo(m.elo),"interval95":m.elo_interval.map(elo),
            "small_sample":m.small_sample,"degenerate":m.degenerate,"resamples":m.resamples,"seed":m.seed}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stops_on_first_crossing_and_keeps_likelihood_path() {
        let mut p: Profile = serde_json::from_str(include_str!(
            "../../../../../../benchmarks/profiles/smoke.json"
        ))
        .unwrap();
        p.games = 200;
        p.sprt = Some(
            serde_json::from_value(
                json!({"elo0":0.0,"elo1":1000.0,"alpha":0.05,"beta":0.05,"maximum_pairs":100}),
            )
            .unwrap(),
        );
        let mut analysis = Analysis::new(&p).unwrap();
        let mut id = 0;
        while !analysis.stopped() {
            analysis.add(id, [Outcome::Win, Outcome::Win]).unwrap();
            id += 1;
        }
        assert!(analysis.games() < p.games);
        assert!(analysis.add(id, [Outcome::Loss, Outcome::Loss]).is_err());
        assert_eq!(
            analysis.summary(&p).unwrap()["decision"],
            "support_alternative"
        );
    }
}
