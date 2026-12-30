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

## Timed play and Hash

Use `benchmarks/profiles/timed.json` in the same run and replay commands.
The per-side clock starts at `clock_ms`. Position setup, search and any
transport within each move request count. Startup, game reset and the
referee's own work are outside the clock. A successful response taking at
least the remaining time flags before its move can count. Only an on-time
response earns `increment_ms`. A player error invalidates the trial even
when late. In-process searches can only be timed when they return.

Terminal positions take precedence before a request. A flag against a bare
king is a draw. The referee also detects standard dead-material cases.
This material policy cannot prove every theoretically dead position.
Runs exceeding the predeclared `max_forfeits` (default zero) retain raw
diagnostics and receive no valid report.

A local PSQT self-play pilot on Apple M4 Pro with one worker, depth cap
three, 1500 ms plus 20 ms, and zero allowed forfeits produced two draws and
zero time losses. The one-minute load average was 7.14 before and 7.05
after. This checks clock accounting under load. Use a longer control, higher
depth cap and an idle host for strength trials.

The UCI binary retains its 1024 MiB default. Set `CHESS_KIT_HASH_MB` before
launch for a smaller initial allocation. Use `setoption name Hash value 16`
before position setup or after `ucinewgame` to replace the table. Both
interfaces accept 1 through 4096 MiB.

## Isolated UCI players

Build the engine with `cargo build --release --locked --bin chess-kit`.
Create a profile from depth.json using an absolute path and the SHA-256 of
an executable you trust. Child processes run with your account permissions.

```sh
mkdir -p results
python3 - <<'PY'
from pathlib import Path
import hashlib, json
binary = Path("target/release/chess-kit").resolve()
seat = {"process": {"binary": str(binary), "sha256": hashlib.sha256(binary.read_bytes()).hexdigest()}}
profile = json.loads(Path("benchmarks/profiles/depth.json").read_text())
profile.update(baseline=seat, candidate=seat)
Path("results/process.json").write_text(json.dumps(profile))
PY
target/release/experiment run results/process.json results/paired
target/release/experiment replay results/paired
```

Use one local seat for transport smoke tests. Use two processes and a
timed profile for comparisons. The runner pins each binary, requires an
advertised Hash spin range, requests the table budget and waits for readiness.
UCI cannot prove that an engine obeys an option. Node budgets are rejected
for process players. Reserve extra space for third-party engine startup
allocations. Chess-kit honors the launcher's initial hash budget.

The arena uses the comm crate's UCI move codec. The TUI's interactive
transport and message handling stay separate from match deadlines.
Startup stages and fixed-depth replies have 30-second deadlines. Timed
replies have a 250 ms grace window to report a flag. A stalled process,
invalid reply or crash instead invalidates the run. Shutdown requests stop
and quit before killing and reaping the child. Each stderr log retains the
first 16 KiB. The manifest and sealed logs support offline replay.

### Independent cross-check

With `chess==1.11.2` available in a separate Python environment, run
`CHESS_KIT_HASH_MB=1 python3 crates/test-utils/bench/tools/independent.py target/release/chess-kit results/paired`.
The optional script independently runs the paired depth-two schedule with
python-chess and checks moves and termination. Seed 42 produced four
repetition draws in 25, 25, 73 and 73 plies with no discrepancies. The mixed
local/process smoke test also drew both games. No tagged release was
available for a published-release comparison. The release builds on the
clock and process branches produced identical engine bytes and two timed
draws with zero flags. Repeat against a published engine once available.

## Release history

Freeze an anchor once. For each release or evaluator milestone, register
the candidate from its clean source checkout. Keep the registry and run
directories at stable paths. Each registration copies the executable,
preserves permissions and records its SHA-256, source revision and recipe.
Run the following from the workspace root, using separate checkout paths
for `ANCHOR` and `CANDIDATE` and the actual CPU model for `CHESS_KIT_CPU`.

```sh
cargo build --locked --release -p chess-kit-bench --bins
mkdir -p results
for role in anchor candidate; do
    if [ "$role" = anchor ]; then source_dir="$ANCHOR"; else source_dir="$CANDIDATE"; fi
    (cd "$source_dir" && cargo build --locked --release --bin chess-kit) || exit 1
    target/release/baseline register "results/$role" "$source_dir/target/release/chess-kit" \
        "$(git -C "$source_dir" rev-parse HEAD)" 'cargo build --locked --release --bin chess-kit'
    target/release/baseline verify "results/$role"
done
```

For later releases keep the existing anchor and give each new candidate a
fresh directory. Review the registrations, profile and plan before play.
The release command uses the profile's reserved suite as the playing suite
and checks for overlap with development. It replaces the local seat names
with two identically configured UCI processes. This example exercises the
format on the public fixture. Use an independent private holdout and a
predeclared, adequately powered sample for actual decisions.

```sh
python3 - <<'PY'
import hashlib, json, os
from pathlib import Path

def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()

profile = "benchmarks/profiles/timed.json"
plan = {
    "profile": profile,
    "cpu": os.environ["CHESS_KIT_CPU"],
    "holdout_sha256": digest(json.loads(Path(profile).read_text())["reserved"]),
}
for role in ("anchor", "candidate"):
    plan[role] = "results/" + role
    plan[role + "_manifest_sha256"] = digest(plan[role] + "/baseline.json")
with open("results/plan.json", "x") as output:
    json.dump(plan, output, indent=2)
PY
target/release/experiment compare results/plan.json results/trial
target/release/experiment compare results/plan.json results/repeat
target/release/experiment replay results/trial
target/release/experiment history results/report results/trial results/repeat
```

History regenerates `history.md` and `history.json` offline after checking
the registered metadata, binaries, raw games and compatible conditions.
Keep all attempts in the report. Recorded worker failures and unstable
runs appear without scores. Missing or corrupted archives fail validation.
A repeat checks reproducibility and supplies no independent new openings.
Compare rows against the same anchor under matching conditions. Treat
different CPUs, concurrency, clocks or suites as separate series. Do not
sum selected sequential gains or interpret relative Elo as an absolute
rating. Retire exposed holdouts from strength decisions, version the next
suite and rerun the anchor when starting a new series.

### Pilot

On Apple M4 Pro, the PSQT anchor at `d0f2d71` used the default release
build. The candidate at `e8cd240` used `CARGO_PROFILE_RELEASE_OPT_LEVEL=2`
to exercise a distinct executable. With the timed example, anchor self-play,
candidate and repeat each recorded one win and one loss, zero time losses
and zero failures. The two reports regenerated byte for byte. One pair
produces a degenerate interval. These revisions share the evaluator and
the pilot tests the registry and reporting workflow only.
