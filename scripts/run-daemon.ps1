<#
.SYNOPSIS
    Build and run the whatsrust daemon, with the variables from `.env` loaded.

.DESCRIPTION
    - Loads KEY=VALUE lines from `.env` in the repo root (variables already set in the shell win).
    - Sets a default RUST_LOG, and WHATSRUST_LOG_DIR=logs (log files) when none is set.
    - Builds the daemon (cargo build), then runs it. Extra arguments go to whatsrust.exe.
    - With WHISPER_MODEL_PATH set (a ggml model), builds with local Whisper (`local-whisper`
      feature; `-Cuda` for an NVIDIA GPU).
    To run the daemon and the pilot together, use run.ps1.

.EXAMPLE
    .\scripts\run-daemon.ps1            # build (debug) and run
    .\scripts\run-daemon.ps1 -Restart   # stop a running daemon first
    .\scripts\run-daemon.ps1 -NoBuild   # run the last build as is
    .\scripts\run-daemon.ps1 -Release   # optimized build
    .\scripts\run-daemon.ps1 -Cuda      # local Whisper on the GPU
#>
param(
    [switch]$Release,
    [switch]$Cuda,
    [switch]$NoBuild,
    [switch]$Restart,
    [Parameter(ValueFromRemainingArguments = $true)][string[]]$DaemonArgs
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\common.ps1"
Set-Location $RepoRoot

Import-DotEnv
Set-RunDefaults
Stop-RepoProcess 'whatsrust' $Restart

if (-not $NoBuild) {
    & cargo @(Get-DaemonBuildArgs $Release $Cuda)
    if ($LASTEXITCODE -ne 0) { Write-Host 'Build failed.' -ForegroundColor Red; exit $LASTEXITCODE }
}

Write-TranscriptionStatus
$profileDir = if ($Release) { 'release' } else { 'debug' }
& (Join-Path $RepoRoot "target\$profileDir\whatsrust.exe") @DaemonArgs
exit $LASTEXITCODE
