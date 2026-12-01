#!/usr/bin/env bash
set -euo pipefail

app="${XDG_DATA_HOME:-$HOME/.local/share}/belladonna-runtime"
export PLAYWRIGHT_DRIVER_PATH="${PLAYWRIGHT_DRIVER_PATH:-$app/playwright}"
export PLAYWRIGHT_BROWSERS_PATH="${PLAYWRIGHT_BROWSERS_PATH:-$app/browsers}"
export PLAYWRIGHT_NO_SIGNAL_HANDLER=1
exec "$app/bin/${0##*/}" "$@"
