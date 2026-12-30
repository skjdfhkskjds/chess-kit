# Opening suites

These version-one suites were authored for chess-kit and are released under
CC0-1.0. They contain short legal coordinate move sequences from the initial
position. Development positions cover open, closed, asymmetric and Black-to-move
starts. The reserved suite contains separate flank and Indian starts.

The reserved suite supports occasional confirmation and should be replaced after
repeated exposure. These small suites exercise orchestration and are insufficient
for precise strength claims. Expand and version the suite before large matches.

Each TSV row contains an ID, root FEN and space-separated move prefix. Preserve
the raw file and SHA256SUMS with the experiment. Scheduling validates the reached
positions, rejects duplicates across both suites and uses SplitMix64 with
unbiased rejection sampling and Fisher-Yates. Persist every ScheduledGame in
order, alongside seed, depth and suite version.
