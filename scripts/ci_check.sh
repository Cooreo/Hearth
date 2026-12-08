#!/usr/bin/env bash
# Publish a text file as a neutral check run. The sandbox cannot download Actions log
# blobs, so compiler and measurement output is exposed through the Checks API instead.
# Usage: scripts/ci_check.sh "<check name>" <file> ["<title>"]
set -euo pipefail
name="$1"
file="$2"
title="${3:-Diagnostics}"
tmp="$(mktemp)"
trap 'rm -f "$tmp"' EXIT
{
  printf '```text\n'
  tail -c 55000 "$file"
  printf '\n```\n'
} > "$tmp"
jq -Rs --arg name "$name" --arg title "$title" --arg sha "$GITHUB_SHA" \
  '{name: $name, head_sha: $sha, status: "completed", conclusion: "neutral", output: {title: $title, summary: .}}' "$tmp" \
  | gh api --method POST "repos/$GITHUB_REPOSITORY/check-runs" --input - > /dev/null
