# Sequential playing-strength experiments

The local experiment command supports depth, node limits and sudden death
with increment. For timed trials use the [clock profile](../benchmarks/profiles/timed.json)
and match the pair cap to the schedule. Node limits and clocks are exclusive.

The example profile predeclares its stopping rule.

```json
"sprt": {
  "elo0": 0.0,
  "elo1": 10.0,
  "alpha": 0.05,
  "beta": 0.05,
  "maximum_pairs": 2
}
```

The pair cap must equal half the declared game schedule. The tiny two-pair
example demonstrates orchestration and will usually be inconclusive. A real
strength experiment needs a sufficiently large and diverse opening suite.

Run and replay the example from the repository root.

```sh
cargo run --release -p chess-kit-bench --bin experiment -- run benchmarks/profiles/sprt.json results/sprt
cargo run --release -p chess-kit-bench --bin experiment -- replay results/sprt
```

The manifest freezes hypotheses, errors, pair cap, suites and search limits
before any game. Complete pairs update the likelihood in schedule order.
The first boundary crossing stops further games. The final seal lists the
completed game count, and replay rejects extra sampled pairs after the
crossing. An incomplete or faulty game leaves the run unsealed and invalid.
The summary records both boundaries, the full likelihood path and one of
support_null, support_alternative or inconclusive. support_null does not prove
a regression. Fixed-sample Elo intervals are omitted for sequential runs.

See [the model description](../crates/test-utils/stats/README.md) for the
logistic Elo scale, regularization, independent reference generator and seeded
calibration results. Wald error rates are nominal for this composite model.

For an external comparison, preserve the same binaries, opening order, clocks,
color reversal and hypotheses when running fastchess or cutechess. Compare raw
paired counts and LLRs against the pinned model before interpreting agreement.
Different Elo models and regularization can yield different likelihoods.
The included Decimal reference generator is the independent numerical
cross-check and requires no external runner at runtime.
