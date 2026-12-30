# Benchmarking evaluator changes

Run from the repository root on an idle machine. Set `CHESS_KIT_CPU` to the
actual processor model if detection is unavailable. Use a fresh output path
for every attempt.

```sh
cargo build --locked --release -p chess-kit-bench --bin experiment
for profile in smoke nodes depth; do
    target/release/experiment run "benchmarks/profiles/$profile.json" "results/$profile"
    target/release/experiment replay "results/$profile"
done
```

Smoke plays PSQT against itself with 128 nodes per move. Each opening is
played twice with fresh engines and swapped colors. The moves should match
and each identity should score one point per pair. The other profiles put
the no-op evaluator in the candidate seat against PSQT at 512 nodes per
move or depth two. A loss is counted against the candidate in either color.

## Inspecting a run

Keep the whole ignored run directory. The manifest pins the resolved profile,
source and executable hashes, compiler, CPU and suites. The two TSV copies
and schedule preserve the starting positions. Each game JSON holds the moves,
measurements and result. Replay checks the file hashes, recreates the schedule,
validates play and regenerates the summary. A missing completion seal means
the experiment is invalid, even if a summary exists. Preserve partial games
and failure records for diagnosis. Hashes detect corruption within a trusted
archive. They do not authenticate its author.

## Local reference

At revision `2a82442`, Apple M4 Pro, release rustc 1.97.1, seed 42, one
worker and two 1 MiB hash tables, a single pass gave the following results.

| Profile | Candidate W/D/L | Wall seconds | Games/s |
| --- | --- | ---: | ---: |
| smoke | 1/0/1 | 0.261 | 7.7 |
| nodes | 0/1/3 | 0.066 | 60.9 |
| depth | 0/1/3 | 0.061 | 65.7 |

Elapsed time includes process startup and file writes, excluding build and
replay. Peak child RSS across the sequence including replays was 5.6 MiB
using macOS getrusage. Startup and cache effects dominate these tiny runs.
CI exercises deterministic seed swaps, asymmetric scoring, a real alternate
evaluator and failure handling. Keep large experiments manual.

The suite has four development openings and two separate reserved starts.
One or two pairs cannot estimate strength reliably. A degenerate bootstrap
can report a zero-width interval even with extreme uncertainty. Use fixed
work to diagnose search behavior, performance benchmarks to measure cost
and held-out labels to check calibration. For strength at equal time, freeze
a much larger independent suite, sample size, machine and clock policy
before play. Report relative results only under those conditions.

## Bounded workers

Set `workers` in the profile to run independent whole pairs concurrently.
The default is one. The maximum is 128 and two hash tables per worker must
fit `memory_mb`. Allow extra headroom for threads, engine state and archives.
The scheduler joins each bounded window and feeds results in opening order.
After a sequential decision, surplus games appear as `excluded-*.json`.
The worker report identifies those pairs by zero-based schedule index.
Any worker failure invalidates the run, including failures in surplus work.
SIGINT and SIGTERM stop dispatch and drain current local calls. Wait for
them to return. Timed results depend on host contention, so keep concurrency
fixed when comparing runs.
