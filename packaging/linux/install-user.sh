#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 2 ]]; then
    echo "Использование: $0 КАТАЛОГ_СБОРКИ КАТАЛОГ_ДАННЫХ" >&2
    exit 2
fi
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
build=$(realpath -- "$1")
data=$(realpath -m -- "$2")
if [[ -n "${BELLADONNA_STAGE_DIR:-}" ]]; then
    stage=$(realpath -m -- "$BELLADONNA_STAGE_DIR")
    bin="$stage/bin"
    share="$stage/share"
else
    bin="$HOME/.local/bin"
    share="${XDG_DATA_HOME:-$HOME/.local/share}"
fi

runtime="$share/belladonna-runtime"
driver="${BELLADONA_PLAYWRIGHT_DRIVER_DIR:-}"
if [[ -z "$driver" ]]; then
    for candidate in "$build"/build/playwright-rs/*/out/playwright-driver/*; do
        if [[ -x "$candidate/node" && -f "$candidate/package/cli.js" ]]; then
            driver="$candidate"
            break
        fi
    done
fi
if [[ ! -x "$driver/node" || ! -f "$driver/package/cli.js" ]]; then
    echo "Драйвер Playwright отсутствует в сборке. Укажите BELLADONA_PLAYWRIGHT_DRIVER_DIR." >&2
    exit 1
fi

install -Dm755 "$build/belladonna" "$runtime/bin/belladonna"
install -Dm755 "$build/belladonna-gui" "$runtime/bin/belladonna-gui"
install -Dm755 "${DUCKDB_LIB_DIR:-$build}/libduckdb.so" "$runtime/bin/libduckdb.so"
mkdir -p "$runtime/playwright"
cp -a -- "$driver"/. "$runtime/playwright/"
env PLAYWRIGHT_BROWSERS_PATH="$runtime/browsers" \
    "$runtime/playwright/node" "$runtime/playwright/package/cli.js" install firefox
install -Dm755 "$root/packaging/linux/launch.sh" "$bin/belladonna"
install -Dm755 "$root/packaging/linux/launch.sh" "$bin/belladonna-gui"
install -Dm644 "$root/assets/icons/coin_purse.svg" "$share/icons/hicolor/scalable/apps/belladonna.svg"
install -Dm644 "$root/packaging/linux/belladonna.desktop" "$share/applications/belladonna.desktop"
if [[ -z "${BELLADONNA_STAGE_DIR:-}" ]]; then
    "$bin/belladonna" --data-dir "$data" init
fi
