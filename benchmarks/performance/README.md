# Evaluator performance

Run `cargo bench -p chess-kit-bench --bench performance` from the repository
root using an idle machine and a release build. Save stdout with the power mode and host load. The report includes the build
revision, an input tree digest (including dirty files), compiler, target,
build flags, CPU, executable and suite SHA-256. If the host restricts CPU
queries, set `CHESS_KIT_CPU` explicitly to the verified processor model.

The original, repository-authored v1 positions cover opening, middlegame and
endgame. These fixtures are released under CC0-1.0. Preserve v1
when adding a new suite so comparisons use identical work.

Both PSQT and no-op evaluation run on identical inputs. Reconstruction and
apply/score/restore are timed independently after warmup. Parity is checked
outside the timed region. One incremental operation plays and scores a deterministic line of up to
eight plies, then pops the accumulator and undoes each move in reverse order.
The output gives the line length. Reconstruction measures a single position. Twenty-one samples report
minimum, median and maximum nanoseconds per operation.

Search uses depth three, a freshly reset 1 MiB table and five measured samples
after one warmup. Each sample records nodes, elapsed nanoseconds, nodes per
second and result checksum. Retain every sample to assess dispersion.

Timing varies with host load and power management. Never enforce elapsed-time
thresholds in shared CI. These measurements explain evaluation cost and do
not establish playing strength.
