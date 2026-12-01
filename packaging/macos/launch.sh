#!/bin/sh
set -eu
dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
export PLAYWRIGHT_DRIVER_PATH="${PLAYWRIGHT_DRIVER_PATH:-$dir/../Resources/playwright}"
export PLAYWRIGHT_BROWSERS_PATH="${PLAYWRIGHT_BROWSERS_PATH:-$dir/../Resources/browsers}"
export PLAYWRIGHT_NO_SIGNAL_HANDLER=1
exec "$dir/${0##*/}-native" "$@"
