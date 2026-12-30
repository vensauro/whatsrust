<#
.SYNOPSIS
    Start whatsrust by itself when you sign in to Windows, with an alert if it stops. Or turn that off.

.DESCRIPTION
    on      Builds, then adds a scheduled task (whatsrust-<instance>) that runs watch.ps1 when you
            sign in and every 5 minutes: it starts the daemon and the pilot when they are not
            running, and shows a Windows notification when they stopped, cannot start or lost
            WhatsApp. Starts them right away too. No administrator rights needed. Also adds
            "Turn off whatsrust (<instance>)" to the Start menu.
    off     Removes the task and the Start menu entry, and stops the daemon and the pilot. Without
            -Instance, does it for every instance. Messages, settings and the WhatsApp login stay.
    status  Shows what is on and what is running.

    Run "on" again after updating the code: the task runs the copies in <instance>\bin.

.EXAMPLE
    .\scripts\autostart.ps1 on -Instance comercial
    .\scripts\autostart.ps1 status
    .\scripts\autostart.ps1 off                      # everything
    .\scripts\autostart.ps1 off -Instance comercial
#>
param(
    [Parameter(Position = 0)][ValidateSet('on', 'off', 'status')][string]$Action = 'status',
    [string]$Instance,
    [switch]$NoBuild,   # on: use the copies already in <instance>\bin
    [switch]$Release,
    [switch]$DebugBuild,
    [switch]$Pause      # wait for Enter at the end (used by the Start menu entry)
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\common.ps1"

$TaskPrefix = 'whatsrust-'
$WindowsPowerShell = Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'

function Get-ShortcutPath([string]$Name) {
    Join-Path ([Environment]::GetFolderPath('Programs')) "Turn off whatsrust ($Name).lnk"
}

# The tasks made by this script; the instance folder is kept in the description.
function Get-WatchTask([string]$Name) {
    $pattern = if ($Name) { "$TaskPrefix$Name" } else { "$TaskPrefix*" }
    Get-ScheduledTask -TaskName $pattern -TaskPath '\' -ErrorAction SilentlyContinue |
        Where-Object { $_.Actions[0].Arguments -like '*watch.ps1*' }
}

function Enable-Autostart {
    if (-not $Instance) {
        $names = (Get-ChildItem (Get-InstancesRoot) -Directory -ErrorAction SilentlyContinue).Name -join ', '
        Write-Host "Say which number: .\scripts\autostart.ps1 on -Instance <name>. Found: $names" -ForegroundColor Yellow
        exit 1
    }
    $dir = Resolve-Instance $Instance
    Import-DotEnv $dir
    $useRelease = -not $DebugBuild
    if (-not $NoBuild) {
        Push-Location $RepoRoot
        try {
            & cargo @(Get-DaemonBuildArgs $useRelease)
            if ($LASTEXITCODE -ne 0) { Write-Host 'Daemon build failed; nothing changed.' -ForegroundColor Red; exit 1 }
            $pilotArgs = @('build', '-p', 'whatsrust-pilot')
            if ($useRelease) { $pilotArgs += '--release' }
            & cargo @pilotArgs
            if ($LASTEXITCODE -ne 0) { Write-Host 'Pilot build failed; nothing changed.' -ForegroundColor Red; exit 1 }
        } finally { Pop-Location }
        # Holds the watcher off until the new copies are in place.
        Stop-RepoProcess 'whatsrust-pilot' $true $dir
        Stop-RepoProcess 'whatsrust' $true $dir
        $profileDir = if ($useRelease) { 'release' } else { 'debug' }
        Get-RunExe 'whatsrust' $profileDir $dir | Out-Null
        Get-RunExe 'whatsrust-pilot' $profileDir $dir | Out-Null
    }
    if (-not (Test-Path (Join-Path $dir 'bin\whatsrust.exe'))) {
        Write-Host "No whatsrust.exe in $dir\bin; run again without -NoBuild." -ForegroundColor Red
        exit 1
    }
    Resume-Autostart $dir
    Remove-Item (Join-Path $dir 'autostart.json') -ErrorAction SilentlyContinue

    $user = [Security.Principal.WindowsIdentity]::GetCurrent().Name
    # conhost --headless: no console window flashes on every check.
    $taskAction = New-ScheduledTaskAction -Execute (Join-Path $env:SystemRoot 'System32\conhost.exe') -Argument (
        "--headless `"$WindowsPowerShell`" -NoProfile -ExecutionPolicy RemoteSigned -File `"$PSScriptRoot\watch.ps1`" -InstanceDir `"$dir`"")
    $triggers = @(
        New-ScheduledTaskTrigger -AtLogOn -User $user
        New-ScheduledTaskTrigger -Once -At (Get-Date).AddMinutes(5) -RepetitionInterval (New-TimeSpan -Minutes 5)
    )
    # Batteries: laptops must not stop it. Priority 5: the default (7) would slow the daemon down.
    $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
        -StartWhenAvailable -MultipleInstances IgnoreNew -ExecutionTimeLimit (New-TimeSpan -Minutes 4) -Priority 5
    $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Limited
    $name = "$TaskPrefix$(Split-Path -Leaf $dir)"
    Register-ScheduledTask -TaskName $name -Action $taskAction -Trigger $triggers -Settings $settings `
        -Principal $principal -Description $dir -Force | Out-Null

    $link = (New-Object -ComObject WScript.Shell).CreateShortcut((Get-ShortcutPath (Split-Path -Leaf $dir)))
    $link.TargetPath = $WindowsPowerShell
    $link.Arguments = "-NoProfile -ExecutionPolicy RemoteSigned -File `"$PSCommandPath`" off -Instance `"$(Split-Path -Leaf $dir)`" -Pause"
    $link.Description = 'Stops whatsrust and its automatic start'
    $link.Save()

    Start-ScheduledTask -TaskName $name
    Write-Host "Automatic start is on for $(Split-Path -Leaf $dir), and it is starting now." -ForegroundColor Green
    Write-Host "To turn it off: Start menu > 'Turn off whatsrust ($(Split-Path -Leaf $dir))', or .\scripts\autostart.ps1 off"
}

function Disable-Autostart {
    $targets = @{}   # instance name -> folder
    foreach ($t in @(Get-WatchTask $Instance)) {
        if (-not $t) { continue }
        $targets[$t.TaskName.Substring($TaskPrefix.Length)] = $t.Description
        # The task goes first, so it cannot start again what is stopped below.
        Stop-ScheduledTask -InputObject $t
        Unregister-ScheduledTask -InputObject $t -Confirm:$false
    }
    if ($Instance -and -not $targets.ContainsKey($Instance)) { $targets[$Instance] = Resolve-Instance $Instance }
    if ($targets.Count -eq 0) { Write-Host 'Automatic start was already off.'; return }
    foreach ($name in $targets.Keys) {
        $dir = $targets[$name]
        foreach ($exe in 'whatsrust-pilot', 'whatsrust') { Stop-RepoProcess $exe $true $dir }
        Resume-Autostart $dir
        Remove-Item (Join-Path $dir 'autostart.json'), (Get-ShortcutPath $name) -ErrorAction SilentlyContinue
        Write-Host "whatsrust ($name) is off and will not start by itself. Your data was kept in $dir." -ForegroundColor Green
    }
}

function Show-Autostart {
    $names = @((Get-ChildItem (Get-InstancesRoot) -Directory -ErrorAction SilentlyContinue).Name)
    foreach ($name in $names) {
        $dir = Join-Path (Get-InstancesRoot) $name
        $auto = if (Get-WatchTask $name) { 'on' } else { 'off' }
        $daemon = if (Get-RepoProcess 'whatsrust' $dir) { 'running' } else { 'stopped' }
        $pilot = if (Get-RepoProcess 'whatsrust-pilot' $dir) { 'running' } else { 'stopped' }
        Write-Host "${name}: automatic start $auto, daemon $daemon, pilot $pilot"
    }
}

switch ($Action) {
    'on' { Enable-Autostart }
    'off' { Disable-Autostart }
    'status' { Show-Autostart }
}
if ($Pause) { Read-Host 'Press Enter to close' | Out-Null }
