param([Parameter(Mandatory = $true)][string]$Activation)
$ErrorActionPreference = 'Stop'
if ($Activation -cnotmatch '^belladonna-reminder:[a-f0-9]{32}$') { throw 'Invalid activation token' }

[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null
[Windows.UI.Notifications.ToastNotification, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] > $null
$xml = New-Object Windows.Data.Xml.Dom.XmlDocument
$xml.LoadXml(@"
<toast activationType="protocol" launch="$Activation">
  <visual><binding template="ToastGeneric">
    <text>Пора синхронизировать расходы</text>
    <text>Откройте Белладону, чтобы запустить обмен.</text>
  </binding></visual>
  <actions><action content="Открыть синхронизацию" activationType="protocol" arguments="$Activation"/></actions>
</toast>
"@)
$toast = [Windows.UI.Notifications.ToastNotification]::new($xml)
$toast.ExpirationTime = [DateTimeOffset]::Now.AddMinutes(2)
$notifier = [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('Belladona.Local')
if ($notifier.Setting.ToString() -ne 'Enabled') { throw 'Notifications are disabled' }
$notifier.Show($toast)
