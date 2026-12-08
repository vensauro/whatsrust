# Shared helpers for the run-*.ps1 scripts. Dot-source it: . "$PSScriptRoot\common.ps1"

$RepoRoot = Split-Path -Parent $PSScriptRoot

# Load KEY=VALUE lines from .env in the repo root. Variables already set in the shell win.
function Import-DotEnv {
    $envFile = Join-Path $RepoRoot '.env'
    if (-not (Test-Path $envFile)) { return }
    foreach ($line in Get-Content $envFile) {
        $t = $line.Trim()
        if (-not $t -or $t.StartsWith('#') -or -not $t.Contains('=')) { continue }
        $name, $value = $t.Split('=', 2)
        $name = $name.Trim() -replace '^export\s+', ''
        $value = $value.Trim().Trim('"').Trim("'")
        if (-not [Environment]::GetEnvironmentVariable($name)) {
            [Environment]::SetEnvironmentVariable($name, $value)
        }
    }
    Write-Host 'Loaded .env' -ForegroundColor DarkGray
}

# Processes of this repo's builds (target\*\<name>.exe).
function Get-RepoProcess([string]$Name) {
    Get-Process $Name -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$RepoRoot\target\*" }
}

# Stop running copies of <name>, or explain how and exit when -Restart was not given.
function Stop-RepoProcess([string]$Name, [bool]$Restart) {
    $running = Get-RepoProcess $Name
    if (-not $running) { return }
    if (-not $Restart) {
        Write-Host "$Name is already running (PID $($running.Id -join ', '))." -ForegroundColor Yellow
        Write-Host 'Stop it (Ctrl+C in its window) or run again with -Restart.' -ForegroundColor Yellow
        exit 1
    }
    Write-Host "Stopping $Name (PID $($running.Id -join ', '))..." -ForegroundColor Yellow
    $running | Stop-Process -Force
    $running | Wait-Process -Timeout 15 -ErrorAction SilentlyContinue
}

# cargo build arguments for the daemon: local Whisper when WHISPER_MODEL_PATH is set.
function Get-DaemonBuildArgs([bool]$Release, [bool]$Cuda) {
    $a = @('build', '-p', 'whatsrust', '--bin', 'whatsrust')
    if ($Release) { $a += '--release' }
    if ($Cuda) { $a += @('--features', 'local-whisper-cuda') }
    elseif ($env:WHISPER_MODEL_PATH) { $a += @('--features', 'local-whisper') }
    $a
}

function Write-TranscriptionStatus {
    $key = if ($env:WHISPER_API_KEY) { $env:WHISPER_API_KEY } else { $env:OPENAI_API_KEY }
    if ($env:WHISPER_AUTO -in @('0', 'false', 'off', 'no')) {
        Write-Host 'Audio transcription: off (WHISPER_AUTO)' -ForegroundColor DarkGray
    } elseif ($env:WHISPER_MODEL_PATH) {
        if (-not (Test-Path $env:WHISPER_MODEL_PATH)) {
            Write-Host "Audio transcription: model not found at $env:WHISPER_MODEL_PATH" -ForegroundColor Red
        } else {
            Write-Host "Audio transcription: on (local Whisper, $(Split-Path -Leaf $env:WHISPER_MODEL_PATH))" -ForegroundColor DarkGray
        }
    } elseif ($key -or $env:WHISPER_CMD) {
        $url = if ($env:WHISPER_API_URL) { $env:WHISPER_API_URL } else { 'OpenAI Whisper' }
        Write-Host "Audio transcription: on ($url)" -ForegroundColor DarkGray
    } else {
        Write-Host 'Audio transcription: not configured (set WHISPER_MODEL_PATH or WHISPER_API_KEY in .env)' -ForegroundColor DarkGray
    }
}

# Defaults shared by the daemon and the pilot.
function Set-RunDefaults {
    if (-not $env:RUST_LOG) {
        $env:RUST_LOG = 'info,whatsapp_rust::pdo=debug,whatsapp_rust::history_sync=debug,whatsapp_rust::message=debug'
    }
    if (-not $env:WHATSRUST_LOG_DIR) { $env:WHATSRUST_LOG_DIR = Join-Path $RepoRoot 'logs' }
}
