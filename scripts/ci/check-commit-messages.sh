#!/usr/bin/env bash
set -euo pipefail

if (( $# != 2 )); then
    echo 'usage: check-commit-messages.sh <base> <head>' >&2
    exit 2
fi

# Ignore merges and commits already reachable from the base branch.
commits=$(git log --no-merges --format='%h %s' --end-of-options "$1..$2" --)
prefix='^(added|fixed|removed|refactored): [^[:space:]]'
revert='^Revert ".+"$'
status=0
while read -r sha subject; do
    if [[ -n $sha && ! $subject =~ $prefix && ! $subject =~ $revert ]]; then
        echo "$sha: expected added:, fixed:, removed: or refactored: followed by a space and description." >&2
        status=1
    fi
done <<< "$commits"
exit "$status"
