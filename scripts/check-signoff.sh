#!/bin/sh
# Checks that a commit message is signed off by the commit's author (DCO).
#
# Usage:
#   check-signoff.sh <message-file>   check a message against the configured git identity
#   check-signoff.sh <from> <to>      check every commit in <from>..<to> against its author
set -eu

if [ "$#" -eq 1 ]; then
  expected="Signed-off-by: $(git config user.name) <$(git config user.email)>"
  if ! grep -qxF "$expected" "$1"; then
    echo "Missing DCO sign-off. Commit with -s to add: $expected" >&2
    exit 1
  fi
  exit 0
fi

status=0
for sha in $(git rev-list --no-merges "$1..$2"); do
  expected="Signed-off-by: $(git show -s --format='%an <%ae>' "$sha")"
  if ! git show -s --format=%B "$sha" | grep -qxF "$expected"; then
    echo "$(git show -s --format='%h %s' "$sha"): missing '$expected'" >&2
    status=1
  fi
done
exit "$status"
