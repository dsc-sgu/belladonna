param(
    [Parameter(Mandatory = $true)][string]$BuildDirectory,
    [Parameter(Mandatory = $true)][string]$DataDirectory,
    [Parameter(Mandatory = $true)][string]$PlaywrightDriver
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path "$PSScriptRoot/../..").Path
$build = (Resolve-Path $BuildDirectory).Path
$driver = (Resolve-Path $PlaywrightDriver).Path
$data = [IO.Path]::GetFullPath($DataDirectory)
$install = Join-Path $env:LOCALAPPDATA 'Programs/Belladona'
New-Item -ItemType Directory -Force $install | Out-Null
Copy-Item "$build/belladonna.exe", "$build/belladonna-gui.exe" $install -Force
$duckdb = if ($env:DUCKDB_LIB_DIR) { $env:DUCKDB_LIB_DIR } else { $build }
Copy-Item "$duckdb/duckdb.dll" $install -Force
Copy-Item "$root/assets/icons/coin_purse.ico" "$install/belladonna.ico" -Force
Copy-Item "$PSScriptRoot/launch.cmd" "$install/belladonna.cmd" -Force
Copy-Item "$PSScriptRoot/launch.cmd" "$install/belladonna-gui.cmd" -Force
New-Item -ItemType Directory -Force "$install/playwright" | Out-Null
Copy-Item "$driver/*" "$install/playwright" -Recurse -Force
& windeployqt --qmldir "$root/qml" "$install/belladonna-gui.exe"
if ($LASTEXITCODE) { throw 'windeployqt failed' }
$env:PLAYWRIGHT_BROWSERS_PATH = "$install/browsers"
& "$install/playwright/node.exe" "$install/playwright/package/cli.js" install firefox
if ($LASTEXITCODE) { throw 'Firefox installation failed' }
& "$install/belladonna.exe" --data-dir "$data" init
if ($LASTEXITCODE) { throw 'Belladona initialization failed' }

$startMenu = [Environment]::GetFolderPath('Programs')
$link = (New-Object -ComObject WScript.Shell).CreateShortcut("$startMenu\Белладона.lnk")
$link.TargetPath = "$install\belladonna-gui.exe"
$link.Arguments = '--data-dir "{0}"' -f $data
$link.IconLocation = "$install\belladonna-gui.exe,0"
$link.Save()
