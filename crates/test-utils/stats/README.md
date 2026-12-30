# Sequential paired testing

The model identifier is `logistic-penta-v1`. Observe exactly one completed,
validated color-reversed opening pair per update. Results are from the
candidate's perspective. A pair contributes one of five totals with normalized
scores 0, 0.25, 0.5, 0.75 and 1.

Predeclare logistic Elo hypotheses, alpha, beta and the maximum pair count.
For Elo e the expected per-game score is 1/(1+10^(-e/400)). At each hypothesis,
maximize the multinomial log likelihood subject to the corresponding mean.
Give every bin exactly 0.001 additional counts, including observed bins, to
keep the optimization interior. These counts regularize the likelihood only,
and never appear in the recorded observations or pair cap.

For weights w and total W the maximizing bin probability is
p_i = (w_i/W)/(1+lambda*(s_i-mean)).
A 64-step monotone bisection solves
sum(w_i*(s_i-mean)/(1+lambda*(s_i-mean))) = 0.
The likelihood ratio is log L(H1) minus log L(H0). Hypotheses with expected
score outside (1e-9,1-1e-9) are rejected to avoid floating-point endpoints.

Use Wald boundaries log(beta/(1-alpha)) and log((1-beta)/alpha).
At the first crossing retain the counts, likelihood and decision. Crossings
take precedence over the pair cap. Otherwise reaching the cap is inconclusive.
Subsequent observations return the frozen snapshot. An infrastructure failure
invalidates an unfinished run. Callers must validate pair IDs and completeness
before calling this interface and persist every snapshot for the likelihood
path. The API accepts two complete outcomes and cannot accept a missing game.

Support for H0 does not prove a regression. These are generalized composite
likelihood tests with regularization, so Wald alpha/beta are nominal targets,
not finite-sample guarantees. Do not attach fixed-sample confidence intervals
after sequential stopping. Changes to regularization, score scaling or solver
conventions require a new model identifier.

## Independent reference

Run `python3 crates/test-utils/stats/fixtures/generate.py` to regenerate
the checked-in CSV. This independent implementation uses 60-digit Decimal
arithmetic and safeguarded Newton steps. It verifies normalization and the
constrained mean at 1e-45. Rust compares six sparse and dense distributions at
absolute LLR tolerance 1e-8. No external runner is needed at runtime.

## Calibration

Run the ignored seeded experiment explicitly in release mode.

```sh
cargo test --release -p chess-kit-stats seeded_calibration -- --ignored --nocapture
```

The experiment uses independent synthetic game outcomes, paired before
observation, with a fixed SplitMix64 seed of 0x51e7. It reports H0 decisions,
H1 decisions and inconclusive runs separately. Its 12% error-rate guard is a
regression tolerance, not a claim of 5% coverage. Inspect actual frequencies
and sample sizes. The trials cover only the documented outcome distributions.
Opening correlations and other draw rates need additional calibration before
production acceptance. A/A engine matches test orchestration and provide no
substitute for these simulations.

Recorded calibration on the implementation in this change:

| Alternative | True Elo | Draw rate | Cap | Runs | H0 | H1 | Inconclusive |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 100 | 0 | 0.4 | 2000 | 1000 | 962 | 38 | 0 |
| 100 | 100 | 0.4 | 2000 | 1000 | 56 | 944 | 0 |
| 10 | 0 | 0.6 | 20000 | 128 | 123 | 5 | 0 |
| 10 | 10 | 0.6 | 20000 | 128 | 8 | 120 | 0 |
| 10 | 0 | 0.6 | 100 | 128 | 0 | 0 | 128 |
| 10 | 10 | 0.6 | 100 | 128 | 0 | 0 | 128 |

The observed false-positive rates are 3.8% and 3.9%, and false-negative rates
are 5.6% and 6.25%. The smaller experiment has substantial sampling
uncertainty. These observations support a pilot of the model, not a universal
coverage guarantee. A short cap produces entirely inconclusive results in the
documented streams.
