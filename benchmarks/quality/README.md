# Static evaluation quality

Use a clean baseline checkout to calibrate once. Save the printed scale with
the dataset checksum and baseline commit. Reuse that exact file and scale
for every candidate. The score command evaluates PSQT and a constant neutral
control without searching or changing weights.

```sh
file=benchmarks/quality/sample-v1.tsv
shasum -a 256 "$file"
k=$(cargo run --locked --release -p chess-kit-bench --bin quality -- calibrate "$file")
cargo run --locked --release -p chess-kit-bench --bin quality -- score "$file" "$k"
```

The included CC0-1.0 fixture contains original, hand-authored positions with
synthetic results. It exercises the importer and arithmetic. It cannot estimate
playing strength. Its neutral control scores 1/6 mean squared error on three
test positions, one win, one loss and one draw.

## Import format

Provide UTF-8 TSV with the exact two headers in the fixture. The metadata
fields are format version, source identifier, license, reference engine build
and search settings. Use two hyphen fields for an unannotated dataset.
Pin annotations to the same engine digest, options and search limit.

- Assign entire games to `train` or `test` before running either command.
  Use stable game IDs and one result per game. Remove repeated piece placements
  before import, even when turn, castling rights, en passant or clocks differ.
  Imports fail on duplicates, inconsistent game labels or cross-split leakage.
- Supply a phase and theme for every position. Use White's final game result
  (`1-0`, `0-1`, `1/2-1/2`) and a standard six-field FEN from a legal game.
- Enter `-` for missing reference values. Use side-to-move `cp:N` or `mate:N`
  with a signed nonzero mate distance. The importer flips Black's annotations
  to White's perspective. Static PSQT scores are already White-relative.

Calibration picks the smallest K minimizing training squared error on a grid
from 0.01 through 4.00 in steps of 0.01. For score s, expected White points
are `1 / (1 + 10^(-K*s/400))`. The score report weights test positions equally
and gives counts and mean squared error overall, by phase and by theme.
Centipawn mean absolute error excludes mates. Mate columns count predictions
favoring the annotated winner and the total number of mate annotations.
