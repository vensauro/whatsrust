<#
.SYNOPSIS
    Build and run the whatsrust daemon and whatsrust-pilot together, in this window.

.DESCRIPTION
    - Loads .env, stops copies of both that are already running, builds both (the daemon has
      local tinyasr built in).
    - Starts the daemon in this console (its REPL still reads what you type), waits for its
      API, then runs the pilot in the foreground.
    - Logs also go to logs\whatsrust.log.<date> and logs\pilot.log.<date>.
    - Ctrl+C stops both.
    - With -Instance <name>, runs both in Documents\whatsrust-instances\<name> (that number's
      whatsapp.db, downloads, logs, .env with WHATSRUST_PORT, and pilot.toml), and stops only
      that instance. Run one console per instance (one per WhatsApp number).

.EXAMPLE
    .\scripts\run.ps1                # build (release) and run
    .\scripts\run.ps1 -NoBuild
    .\scripts\run.ps1 -DebugBuild    # unoptimized debug build
    .\scripts\run.ps1 -Instance comercial
#>
param(
    [string]$Instance,
    [switch]$NoBuild,
    [switch]$Release,
    [switch]$DebugBuild,
    [string]$Config = 'pilot.toml'
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\common.ps1"
Set-Location $RepoRoot
$instanceDir = Resolve-Instance $Instance

Import-DotEnv $instanceDir
Set-RunDefaults $instanceDir
Stop-RepoProcess 'whatsrust-pilot' $true $instanceDir
Stop-RepoProcess 'whatsrust' $true $instanceDir

$useRelease = -not $DebugBuild
if (-not $NoBuild) {
    & cargo @(Get-DaemonBuildArgs $useRelease)
    if ($LASTEXITCODE -ne 0) { Write-Host 'Daemon build failed.' -ForegroundColor Red; exit $LASTEXITCODE }
    Build-WebUi
    $pilotArgs = @('build', '-p', 'whatsrust-pilot')
    if ($useRelease) { $pilotArgs += '--release' }
    & cargo @pilotArgs
    if ($LASTEXITCODE -ne 0) { Write-Host 'Pilot build failed.' -ForegroundColor Red; exit $LASTEXITCODE }
}

$profileDir = if ($useRelease) { 'release' } else { 'debug' }
$daemonExe = Get-RunExe 'whatsrust' $profileDir $instanceDir
$pilotExe = Get-RunExe 'whatsrust-pilot' $profileDir $instanceDir
Set-Location (Get-RunDir $instanceDir)
Write-TranscriptionStatus
Write-Host "Logs: $env:WHATSRUST_LOG_DIR" -ForegroundColor DarkGray

# The daemon shares this console: Ctrl+C reaches it, and its REPL reads what you type.
$daemon = Start-Process -FilePath $daemonExe -WorkingDirectory (Get-Location).Path -NoNewWindow -PassThru
try {
    $port = if ($env:WHATSRUST_PORT) { [int]$env:WHATSRUST_PORT } else { 7270 }
    $deadline = (Get-Date).AddSeconds(60)
    $up = $false
    while (-not $up -and (Get-Date) -lt $deadline -and -not $daemon.HasExited) {
        try {
            $tcp = [System.Net.Sockets.TcpClient]::new()
            $tcp.Connect('127.0.0.1', $port)
            $tcp.Dispose()
            $up = $true
        } catch {
            Start-Sleep -Milliseconds 500
        }
    }
    if ($daemon.HasExited) { Write-Host "Daemon exited (code $($daemon.ExitCode))." -ForegroundColor Red; exit 1 }
    if (-not $up) { Write-Host "Daemon API not up on port $port after 60s; starting the pilot anyway." -ForegroundColor Yellow }

    & $pilotExe --config $Config run
} finally {
    # Ctrl+C reached the daemon too; give it time to shut down cleanly before forcing it.
    if (-not $daemon.HasExited) {
        if (-not $daemon.WaitForExit(8000)) {
            Write-Host 'Stopping daemon...' -ForegroundColor Yellow
            Stop-Process -Id $daemon.Id -Force -ErrorAction SilentlyContinue
        }
    }
}
