use chess_kit_stats::{DefaultPairedStats, Elo, Outcome, PairedStats};
use serde_json::{Value, json};

use super::{Profile, Result};

fn elo(estimate: Elo) -> Value {
    match estimate {
        Elo::Finite(n) => json!(n),
        Elo::NegativeInfinity => json!("-inf"),
        Elo::PositiveInfinity => json!("+inf"),
    }
}

#[derive(Default)]
pub(super) struct Analysis {
    stats: DefaultPairedStats,
}

impl Analysis {
    pub(super) fn new(_: &Profile) -> Result<Self> {
        Ok(Self::default())
    }

    pub(super) fn add(&mut self, id: u64, [white, black]: [Outcome; 2]) -> Result<()> {
        self.stats
            .observe(id, Some(white), Some(black))
            .map_err(|e| format!("{e:?}"))
    }

    pub(super) fn summary(&self, p: &Profile) -> Result<Value> {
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
