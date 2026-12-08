<#
.SYNOPSIS
    Build and run the whatsrust daemon and whatsrust-pilot together, in this window.

.DESCRIPTION
    - Loads .env, stops copies of both that are already running, builds both (the daemon with
      local Whisper when WHISPER_MODEL_PATH is set).
    - Starts the daemon in this console (its REPL still reads what you type), waits for its
      API, then runs the pilot in the foreground.
    - Logs also go to logs\whatsrust.log.<date> and logs\pilot.log.<date>.
    - Ctrl+C stops both.

.EXAMPLE
    .\scripts\run.ps1
    .\scripts\run.ps1 -NoBuild
    .\scripts\run.ps1 -Cuda          # local Whisper on the GPU
#>
param(
    [switch]$NoBuild,
    [switch]$Release,
    [switch]$Cuda,
    [string]$Config = 'pilot.toml'
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\common.ps1"
Set-Location $RepoRoot

Import-DotEnv
Set-RunDefaults
Stop-RepoProcess 'whatsrust-pilot' $true
Stop-RepoProcess 'whatsrust' $true

if (-not $NoBuild) {
    & cargo @(Get-DaemonBuildArgs $Release $Cuda)
    if ($LASTEXITCODE -ne 0) { Write-Host 'Daemon build failed.' -ForegroundColor Red; exit $LASTEXITCODE }
    $pilotArgs = @('build', '-p', 'whatsrust-pilot')
    if ($Release) { $pilotArgs += '--release' }
    & cargo @pilotArgs
    if ($LASTEXITCODE -ne 0) { Write-Host 'Pilot build failed.' -ForegroundColor Red; exit $LASTEXITCODE }
}

$profileDir = if ($Release) { 'release' } else { 'debug' }
$daemonExe = Join-Path $RepoRoot "target\$profileDir\whatsrust.exe"
$pilotExe = Join-Path $RepoRoot "target\$profileDir\whatsrust-pilot.exe"
Write-TranscriptionStatus
Write-Host "Logs: $env:WHATSRUST_LOG_DIR" -ForegroundColor DarkGray

# The daemon shares this console: Ctrl+C reaches it, and its REPL reads what you type.
$daemon = Start-Process -FilePath $daemonExe -NoNewWindow -PassThru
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
