#!/usr/bin/env bash
set -euo pipefail

if (( $# != 1 )); then
    echo 'usage: check-pr-title.sh "title"' >&2
    exit 2
fi

pattern='^(task|feature|fix|testing)\([^()[:space:]]+\): ([^[:space:]].*)$'
if [[ ! $1 =~ $pattern || $1 == *$'\n'* ]]; then
    echo 'Use task, feature, fix or testing with a scope. Example: task(ci): check pull request titles' >&2
    exit 1
fi

description=${BASH_REMATCH[2]}
read -r -a words <<< "$description"
if (( ${#words[@]} < 3 || ${#words[@]} > 10 )) ||
    [[ $description =~ [[:upper:]] || $description =~ \.[[:space:]]*$ ]]; then
    echo 'Use 3–10 lowercase words without a final period in the description.' >&2
    exit 1
fi
