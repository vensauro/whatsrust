<#
.SYNOPSIS
    One check of an instance: start what is not running, and notify when something is wrong.

.DESCRIPTION
    Run by the scheduled task that autostart.ps1 creates, when you sign in and every 5 minutes.
    Runs under Windows PowerShell 5.1, which can show notifications without extra modules.
    Starts the copies in <InstanceDir>\bin; never builds. What it did goes to logs\autostart.log.
#>
param([Parameter(Mandatory)][string]$InstanceDir)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\common.ps1"

$name = Split-Path -Leaf $InstanceDir
$stateFile = Join-Path $InstanceDir 'autostart.json'
$now = Get-Date

function Write-WatchLog([string]$Text) {
    $logs = Join-Path $InstanceDir 'logs'
    New-Item -ItemType Directory -Force $logs | Out-Null
    Add-Content (Join-Path $logs 'autostart.log') "$($now.ToString('yyyy-MM-dd HH:mm:ss')) $Text"
}

# -Sticky keeps the notification on screen until dismissed: for problems that need the owner.
function Show-Notification([string]$Title, [string]$Text, [switch]$Sticky) {
    Write-WatchLog "notified: $Title - $Text"
    try {
        $null = [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime]
        $null = [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime]
        $e = { param($s) [Security.SecurityElement]::Escape($s) }
        $scenario = if ($Sticky) { ' scenario="reminder"' } else { '' }
        $xml = New-Object Windows.Data.Xml.Dom.XmlDocument
        $xml.LoadXml("<toast$scenario><visual><binding template=`"ToastGeneric`"><text>$(& $e $Title)</text>" +
            "<text>$(& $e $Text)</text></binding></visual>" +
            '<actions><action activationType="system" arguments="dismiss" content=""/></actions></toast>')
        # Notifications need a registered app: Windows PowerShell's own.
        $app = '{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe'
        [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($app).Show(
            (New-Object Windows.UI.Notifications.ToastNotification $xml))
    } catch {
        Write-WatchLog "could not show the notification: $_"
    }
}

# A run script is building or restarting this instance: leave it alone.
if (Test-AutostartHold $InstanceDir) { exit 0 }

# session: Windows sign-in this state is about; offline_since: WhatsApp down since;
# problem / problem_at: last problem notified, so one problem is not repeated every 5 minutes.
$state = @{ session = ''; offline_since = ''; problem = ''; problem_at = '' }
if (Test-Path $stateFile) {
    try {
        $saved = Get-Content $stateFile -Raw | ConvertFrom-Json
        foreach ($k in @($state.Keys)) { if ($saved.$k) { $state[$k] = [string]$saved.$k } }
    } catch { Write-WatchLog "ignoring unreadable autostart.json: $_" }
}

function Set-Problem([string]$Kind, [string]$Title, [string]$Text, [int]$RepeatHours) {
    $again = $state.problem_at -and ($now - [datetime]$state.problem_at).TotalHours -ge $RepeatHours
    if ($state.problem -eq $Kind -and -not $again) { return }
    Show-Notification $Title $Text -Sticky
    $state.problem = $Kind
    $state.problem_at = $now.ToString('s')
}

# Nothing runs right after signing in, and that is no reason for an alert.
$mySession = (Get-Process -Id $PID).SessionId
$signIn = Get-Process sihost, explorer -ErrorAction SilentlyContinue | Where-Object { $_.SessionId -eq $mySession } |
    Sort-Object StartTime | Select-Object -First 1
$session = if ($signIn) { $signIn.StartTime.ToString('s') } else { 'unknown' }
$firstCheck = $state.session -ne $session
if ($firstCheck) { $state.session = $session; $state.offline_since = '' }

Import-DotEnv $InstanceDir 6>$null
Set-RunDefaults $InstanceDir

$programs = @(@{ exe = 'whatsrust'; args = $null })
if (Test-Path (Join-Path $InstanceDir 'pilot.toml')) {
    $programs += @{ exe = 'whatsrust-pilot'; args = '--config pilot.toml run' }
}
$started = @()
foreach ($p in $programs) {
    if (Get-RepoProcess $p.exe $InstanceDir) { continue }
    $launch = @{
        FilePath = Join-Path $InstanceDir "bin\$($p.exe).exe"
        WorkingDirectory = $InstanceDir
        WindowStyle = 'Hidden'
    }
    if ($p.args) { $launch.ArgumentList = $p.args }
    try { Start-Process @launch } catch { Write-WatchLog "cannot start $($p.exe): $_" }
    $started += $p.exe
}

$failed = @()
if ($started) {
    Write-WatchLog "started $($started -join ', ')"
    Start-Sleep -Seconds 10
    $failed = @($started | Where-Object { -not (Get-RepoProcess $_ $InstanceDir) })
}

if ($failed) {
    Set-Problem 'start' "whatsrust ($name) is not running" `
        "Could not start: $($failed -join ', '). See the logs folder in $InstanceDir." 6
} elseif ($started -and -not $firstCheck) {
    # Restarted fine: say so, but at most once an hour if it keeps stopping.
    $recent = $state.problem -eq 'restarted' -and ($now - [datetime]$state.problem_at).TotalHours -lt 1
    if (-not $recent) {
        Show-Notification "whatsrust ($name) had stopped" "Started again: $($started -join ', ')."
        $state.problem = 'restarted'
        $state.problem_at = $now.ToString('s')
    }
} elseif (-not $started) {
    $port = if ($env:WHATSRUST_PORT) { $env:WHATSRUST_PORT } else { 7270 }
    $headers = @{}
    if ($env:WHATSRUST_API_TOKEN) { $headers.Authorization = "Bearer $env:WHATSRUST_API_TOKEN" }
    $whatsapp = 'no answer'
    try { $whatsapp = (Invoke-RestMethod "http://127.0.0.1:$port/api/status" -Headers $headers -TimeoutSec 10).state } catch {}
    if ($whatsapp -eq 'Connected') {
        if ($state.problem -in 'start', 'offline') {
            Show-Notification "whatsrust ($name) is back" 'It is running and connected to WhatsApp.'
        }
        if ($state.problem -ne 'restarted') { $state.problem = ''; $state.problem_at = '' }
        $state.offline_since = ''
    } else {
        if (-not $state.offline_since) { $state.offline_since = $now.ToString('s') }
        # Short drops fix themselves.
        if (($now - [datetime]$state.offline_since).TotalMinutes -ge 9) {
            $what = if ($whatsapp -eq 'Pairing') {
                "It needs to be linked again: open http://127.0.0.1:$port/api/qr?format=html and scan the code with your phone."
            } else {
                "It is running but not connected to WhatsApp ($whatsapp). New messages are not arriving. Check the internet connection."
            }
            Set-Problem 'offline' "whatsrust ($name) is offline" $what 6
        }
    }
}

$state | ConvertTo-Json | Set-Content $stateFile -Encoding UTF8
