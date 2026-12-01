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
Copy-Item "$PSScriptRoot/belladonna-notify.ps1" $install -Force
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

$application = 'HKCU:\Software\Classes\AppUserModelId\Belladona.Local'
New-Item -Path $application -Force | Out-Null
New-ItemProperty $application -Name DisplayName -Value 'Белладона' -Force | Out-Null
New-ItemProperty $application -Name IconUri -Value "$install\belladonna.ico" -Force | Out-Null
$protocol = 'HKCU:\Software\Classes\belladonna-reminder'
New-Item -Path "$protocol\shell\open\command" -Force | Out-Null
Set-Item -Path $protocol -Value 'URL:Belladona Reminder'
New-ItemProperty $protocol -Name 'URL Protocol' -Value '' -Force | Out-Null
Set-Item -Path "$protocol\shell\open\command" -Value ('"{0}\belladonna.exe" reminder-open "%1"' -f $install)

$startMenu = [Environment]::GetFolderPath('Programs')
$link = (New-Object -ComObject WScript.Shell).CreateShortcut("$startMenu\Белладона.lnk")
$link.TargetPath = "$install\belladonna-gui.exe"
$link.Arguments = '--data-dir "{0}"' -f $data
$link.IconLocation = "$install\belladonna-gui.exe,0"
$link.Save()
$user = [Security.Principal.WindowsIdentity]::GetCurrent().Name
$action = New-ScheduledTaskAction -Execute "$install\belladonna.exe" -Argument ('--data-dir "{0}" reminders tick' -f $data)
$trigger = New-ScheduledTaskTrigger -Once -At (Get-Date).AddMinutes(1)
$trigger.Repetition.Interval = 'PT1M'
$principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive
$settings = New-ScheduledTaskSettingsSet -MultipleInstances IgnoreNew -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
$task = New-ScheduledTask -Action $action -Trigger $trigger -Principal $principal -Settings $settings
Register-ScheduledTask -TaskName 'Belladona Reminders' -InputObject $task -Force | Out-Null
