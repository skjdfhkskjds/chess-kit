#!/usr/bin/env bash
set -euo pipefail

check_subject() {
    local prefix='^(added|fixed|removed|refactored): [^[:space:]]'
    local revert='^Revert ".+"$'
    if [[ ! $2 =~ $prefix && ! $2 =~ $revert ]]; then
        echo "$1: expected added:, fixed:, removed: or refactored: followed by a space and description." >&2
        return 1
    fi
}

if (( $# != 2 )); then
    echo 'usage: check-commit-messages.sh <base> <head> | --message-file <path>' >&2
    exit 2
fi

if [[ $1 == --message-file ]]; then
    message=$(git stripspace --strip-comments < "$2")
    check_subject 'commit message' "${message%%$'\n'*}"
    exit 0
fi

# Ignore merges and commits already reachable from the base branch.
commits=$(git log --no-merges --format='%h %s' --end-of-options "$1..$2" --)
status=0
while read -r sha subject; do
    if [[ -n $sha ]]; then
        check_subject "$sha" "$subject" || status=1
    fi
done <<< "$commits"
exit "$status"
