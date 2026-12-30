#!/usr/bin/env bash
# A missing PR, unavailable commit or API failure is a cache miss.
set -euo pipefail

repo="repos/$GITHUB_REPOSITORY"
head=$(gh api "$repo/commits/$GITHUB_SHA/pulls" --jq \
    '.[] | select(.merged_at and .base.ref == "main" and .merge_commit_sha == env.GITHUB_SHA) | .head.sha')
[[ $head =~ ^[0-9a-f]{40}$ ]] || exit 1

# Actions indexes PR runs by head SHA, but checkout tested the synthetic merge.
runs="$repo/actions/workflows/ci.yml/runs?event=pull_request&status=success&head_sha=$head"
tested=$(gh api "$runs" --jq '.workflow_runs[0].display_title')
[[ $tested =~ ^CI\ ([0-9a-f]{40})$ ]] || exit 1
tree=$(gh api "$repo/git/commits/${BASH_REMATCH[1]}" --jq '.tree.sha')
[[ $tree == "$(git rev-parse 'HEAD^{tree}')" ]] || exit 1
echo "Reusing both checks from $tested for tree $tree"
