#!/usr/bin/env bash
set -euo pipefail
binary=${1:?built wd binary required}
script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
report=$(mktemp)
trap 'rm -f -- "$report"' EXIT
# The synthetic source must deliver frames even when no microphone is present.
if ! "$binary" self-test audio-capture --device null --duration-ms 500 --json >"$report"; then
    echo "Synthetic capture failed. Expected audio frames from the null device." >&2
    cat "$report" >&2
    exit 1
fi
bash "$script_dir/check-audio-capture-report.sh" "$report" 0

# Only the default-input check can skip a machine with no microphone.
status=0
"$binary" self-test audio-capture --duration-ms 500 --json >"$report" || status=$?
bash "$script_dir/check-audio-capture-report.sh" "$report" "$status"
