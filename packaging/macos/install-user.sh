#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 3 ]]; then
    echo "Использование: $0 КАТАЛОГ_СБОРКИ КАТАЛОГ_ДАННЫХ КАТАЛОГ_ДРАЙВЕРА_PLAYWRIGHT" >&2
    exit 2
fi
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
build=$(cd -- "$1" && pwd)
driver=$(cd -- "$3" && pwd)
mkdir -p -- "$2"
data=$(cd -- "$2" && pwd)
app="$HOME/Applications/Belladona.app"
contents="$app/Contents"
bins="$contents/MacOS"
resources="$contents/Resources"
helper="$contents/Helpers/BelladonaReminder.app/Contents"
mkdir -p "$bins" "$resources" "$helper/MacOS" "$HOME/Library/LaunchAgents"
install -m755 "$build/belladonna" "$bins/belladonna-native"
install -m755 "$build/belladonna-gui" "$bins/belladonna-gui"
install -m755 "$root/packaging/macos/launch.sh" "$bins/belladonna"
install -m644 "$root/assets/icons/coin_purse.icns" "$resources/belladonna.icns"
mkdir -p "$resources/playwright"
cp -R "$driver"/. "$resources/playwright/"
env PLAYWRIGHT_BROWSERS_PATH="$resources/browsers" \
    "$resources/playwright/node" "$resources/playwright/package/cli.js" install firefox

write_info() {
    local target=$1 bundle=$2 program=$3 display=$4
    /usr/libexec/PlistBuddy -c Clear -c "Add :CFBundlePackageType string APPL" \
        -c "Add :CFBundleIdentifier string $bundle" -c "Add :CFBundleExecutable string $program" \
        -c "Add :CFBundleName string $display" -c "Add :CFBundleVersion string 1" \
        -c "Add :CFBundleShortVersionString string 0.1.0" -c "Add :LSMinimumSystemVersion string 14.0" \
        "$target" >/dev/null
}
write_info "$contents/Info.plist" local.belladonna belladonna-gui Белладона
/usr/libexec/PlistBuddy -c 'Add :CFBundleIconFile string belladonna.icns' "$contents/Info.plist"
write_info "$helper/Info.plist" local.belladonna.reminder BelladonaReminder Белладона
/usr/libexec/PlistBuddy -c 'Add :LSUIElement bool true' "$helper/Info.plist"
swiftc "$root/packaging/macos/Reminder.swift" -o "$helper/MacOS/BelladonaReminder"
macdeployqt "$app" -qmldir="$root/qml"
codesign --force --deep --sign - "$app"
"$bins/belladonna" --data-dir "$data" init

agent="$HOME/Library/LaunchAgents/local.belladonna.reminders.plist"
uid=$(id -u)
launchctl bootout "gui/$uid/local.belladonna.reminders" 2>/dev/null || true
python3 - "$agent" "$bins/belladonna" "$data" <<'PY'
import plistlib
import sys
with open(sys.argv[1], "wb") as file:
    plistlib.dump({"Label": "local.belladonna.reminders", "StartInterval": 60,
                  "ProgramArguments": [sys.argv[2], "--data-dir", sys.argv[3], "reminders", "tick"]}, file)
PY
launchctl bootstrap "gui/$uid" "$agent"
