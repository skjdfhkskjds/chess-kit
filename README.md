# chess-kit

[chess-kit](#chess-kit) aims to be a modular, open-source chess engine development toolkit written in Rust. The goal is to provide out-of-the-box usable [modules](#modules) to assemble a chess engine, while remaining modular through well-defined types and traits so that builders can easily swap out components to make their own custom engines.

## Developer setup

Setup requires Git, Bash and a Rust toolchain with Cargo, rustfmt and Clippy.
From the repository root, run:

```sh
./scripts/setup.sh
```

The script checks the tools, fetches locked dependencies and enables the
tracked Git hooks. Before each commit, Git runs formatting and Clippy, then
checks the commit message against the same rules as CI. You can rerun setup
after updating the checkout. If you use separate Git configuration per
worktree, run setup in each worktree.

See [Benchmarking](docs/benchmarking.md) to run and replay paired evaluator experiments.

## Design Ideology

[chess-kit](#chess-kit) is built around the following principles:

1. modularity: each component of the chess engine should be encapsulated behind its own trait(s), while still aiming for low(zero)-cost abstractions. Building engines with alternative implementations should be as plug-and-play as possible.
2. extensibility: this engine is not (and will likely never be) "complete". New features, optimizations, and algorithms should always be "one trait away" from being integrated into the existing codebase (see above for topic of modularity).
3. readability: although performance is expected, this project emphasizes code clarity and maintainability. The consequence is that certain optimizations may be ommitted to favour readability.

## Modules

- [arena](crates/test-utils/arena): independent game adjudication for engine experiments
- [attack_table](crates/attack_table): attack table generation and lookup
- [collections](crates/collections): custom collection types
- [comm](crates/comm): communication protocols for chess engines
- [engine](crates/engine): protocol-agnostic engine session API
- [eval](crates/eval): position evaluation algorithms
- [macros](crates/macros): derive macros used by other crates
- [movegen](crates/movegen): move generation logic
- [perft](crates/test-utils/perft): perft utilities for validating move generation
- [position](crates/position): chess board and position representation
- [primitives](crates/primitives): core types used as the building blocks for other modules
- [search](crates/search): chess position search algorithms
- [stats](crates/test-utils/stats): fixed-sample relative Elo and paired opening intervals
- [transposition](crates/transposition): transposition table support
- [tui](crates/tui): interactive terminal client for UCI engines

Shared testing and benchmarking crates live under [`crates/test-utils/`](crates/test-utils).
Keep each utility in its own Cargo package. Tests and benchmarks specific to
one crate stay in that crate's `tests/` and `benches/` directories.

## Architecture

Toolkit crates (`position`, `search`, `eval`, …) stay focused on chess
mechanics. The [`engine`](crates/engine) crate composes them into a single
session API (`Engine`). Entry points are thin presentation
adapters over that API:

- **UCI** (`cargo run`): maps UCI text to `Engine` and prints UCI responses
- **Interactive CLI** (`cargo run --example game`): prompts, board display, and
  human move UX over the same API
- **Interactive TUI** (`cargo run -p chess-kit-tui`): plays as White against
  automatic fixed-depth-6 replies from the workspace engine or another local
  UCI executable; pass `-- --mode analysis` for the analysis board

The default engine is an alias for `EngineSession<PSQTEvalState>`. Select
another `EvalState` when constructing an `EngineSession` to compare evaluators
while keeping move generation, search and table configuration fixed.

## UCI

The top-level binary is a minimal [UCI](https://backscattering.de/chess/uci/)
engine backed by time-controlled iterative deepening:

```sh
cargo run --release
```

It supports the minimum command set needed by common chess GUIs and SPRT
runners: `uci`, `isready`, `ucinewgame`, `position startpos`, `position fen`,
clock-based `go`, `go movetime`, `go depth`, and `quit`. Clock searches allocate
time for the side to move, deepen until that deadline, and return the last fully
completed iteration. An explicit depth is a maximum when combined with a time
control. A positive `go nodes N` budget covers all iterations and quiescence.
If the budget expires before depth one completes, the engine returns a legal
fallback when available and omits depth and score. Combining limits stops
at the first one reached. The synchronous loop also parses `stop` and
`ponderhit`, but does not yet interrupt a running search from a later command.

See [docs/sprt.md](docs/sprt.md) for an initial local SPRT workflow.

### Play in the terminal

An interactive façade displays the current position and searches to depth 6 by
default:

```sh
cargo run --release --example game
```

Use `--depth` to choose a search depth from 1 through 8 plies:

```sh
cargo run --release --example game -- --depth 4
```

You play White. Enter one move at a time in UCI notation, such as `e2e4` or
`e7e8q`; enter `quit` to stop. This interactive façade is an example target and
is not included in the library crates.

### Play in the TUI

Build the engine and launch the full-screen terminal interface:

```sh
cargo build
cargo run -p chess-kit-tui
```

You play White and the engine replies automatically at a fixed search depth of
6. To move either side and control analysis manually, use:

```sh
cargo run -p chess-kit-tui -- --mode analysis
```

See the [TUI README](crates/tui/README.md) for controls, custom engine paths,
and current limitations.

## Testing

Run the same checks as CI from the workspace root.

```sh
cargo xtask lint
cargo xtask test
cargo xtask perft
```

`cargo xtask test` runs the workspace tests except for the perft crate.
`cargo xtask perft` runs that crate in release mode, including the smoke
suite. The larger regression and performance suites remain ignored by default.

Each position/depth pair is an independent integration test. Cargo runs the
cases in parallel by default, reports failures separately, and permits a single
case to be selected by name:

```sh
cargo test -p chess-kit-perft --release --test perft_smoke psqt::case_032 -- --exact
```

Pass `--test-threads=1` after `--` when a serialized run is useful for profiling.

The larger perft suite is useful as a benchmarking tool but superfluous for correctness testing:

```sh
cargo test -p chess-kit-perft --release --test perft_full -- --ignored --no-capture
```
