#!/bin/sh
# Checks that the current branch is named <type>/<short-kebab-description>
# and is not main. A detached HEAD, as during a rebase, is not checked.
set -eu

branch=$(git branch --show-current)
[ -z "$branch" ] && exit 0

if [ "$branch" = "main" ]; then
  echo "Commit on a branch, not on main: git switch -c <type>/<description>" >&2
  exit 1
fi

types="feat|fix|docs|refactor|perf|test|build|ci|chore|revert"
if ! printf '%s\n' "$branch" | grep -qE "^($types)/[a-z0-9]+(-[a-z0-9]+)*$"; then
  echo "Branch '$branch' must be named <type>/<short-kebab-description>, with type one of: $types" >&2
  exit 1
fi
