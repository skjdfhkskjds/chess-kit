#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
if [[ ! -e .git ]] || ! git rev-parse --show-toplevel >/dev/null; then
    echo 'Run this script from a Git checkout of chess-kit.' >&2
    exit 1
fi

hooks_path=$(git config --get core.hooksPath || true)
if [[ -n $hooks_path && $hooks_path != githooks ]]; then
    echo "Existing core.hooksPath is '$hooks_path'. Resolve it before enabling githooks." >&2
    exit 1
fi

if [[ -z $hooks_path ]]; then
    for hook in "$(git rev-parse --git-path hooks)"/*; do
        if [[ -f $hook && -x $hook && $hook != *.sample ]]; then
            echo "Enabling githooks would disable $hook. Resolve the conflict first." >&2
            exit 1
        fi
    done
fi

for script in githooks/pre-commit githooks/commit-msg scripts/ci/check-commit-messages.sh; do
    if [[ ! -x $script ]]; then
        echo "Missing or non-executable script: $script" >&2
        exit 1
    fi
done

if ! cargo fmt --version || ! cargo clippy --version; then
    echo 'Install Cargo, rustfmt and Clippy. With rustup, run: rustup component add rustfmt clippy' >&2
    exit 1
fi
cargo fetch --locked

# Git uses repository-local config when separate worktree config is disabled.
git config --worktree core.hooksPath githooks
echo 'Enabled githooks/pre-commit and githooks/commit-msg.'
