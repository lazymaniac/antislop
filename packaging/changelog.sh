#!/bin/sh
# Prints the feature and fix commits since the last tag (or all of them) as
# a draft CHANGELOG section; edit it into user-facing lines before release. A
# commit marked as breaking (`feat!:`) keeps that word.
set -eu
since=$(git describe --tags --abbrev=0 2>/dev/null || true)
range=${since:+$since..}HEAD
# On its own, so that a failure stops the script instead of an empty draft.
commits=$(git log --no-merges --format=%s "$range")
echo "## Unreleased"
echo
echo "$commits" | sed -nE \
    -e 's/^(feat|fix)(\([^)]*\))?!: */- BREAKING: /p' \
    -e 's/^(feat|fix)(\([^)]*\))?: */- /p'
