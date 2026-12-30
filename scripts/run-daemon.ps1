<#
.SYNOPSIS
    Build and run the whatsrust daemon, with the variables from `.env` loaded.

.DESCRIPTION
    - Loads KEY=VALUE lines from `.env` in the repo root (variables already set in the shell win).
    - Sets a default RUST_LOG, and WHATSRUST_LOG_DIR=logs (log files) when none is set.
    - Builds the daemon (cargo build, with tinyasr built in), then runs it. Extra arguments go to whatsrust.exe.
    - With -Instance <name>, runs in Documents\whatsrust-instances\<name> instead of the repo root:
      that number's own whatsapp.db, downloads and logs, its .env loaded first (WHATSRUST_PORT),
      and only that instance is stopped by -Restart. One instance per WhatsApp number.
    To run the daemon and the pilot together, use run.ps1.

.EXAMPLE
    .\scripts\run-daemon.ps1            # build (release) and run
    .\scripts\run-daemon.ps1 -Restart   # stop a running daemon first
    .\scripts\run-daemon.ps1 -NoBuild   # run the last build as is
    .\scripts\run-daemon.ps1 -DebugBuild # unoptimized debug build
    .\scripts\run-daemon.ps1 -Instance comercial
#>
param(
    [string]$Instance,
    [switch]$Release,
    [switch]$DebugBuild,
    [switch]$NoBuild,
    [switch]$Restart,
    [Parameter(ValueFromRemainingArguments = $true)][string[]]$DaemonArgs
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\common.ps1"
Set-Location $RepoRoot
$instanceDir = Resolve-Instance $Instance

Import-DotEnv $instanceDir
Set-RunDefaults $instanceDir
Stop-RepoProcess 'whatsrust' $Restart $instanceDir

$useRelease = -not $DebugBuild
if (-not $NoBuild) {
    & cargo @(Get-DaemonBuildArgs $useRelease)
    if ($LASTEXITCODE -ne 0) { Write-Host 'Build failed.' -ForegroundColor Red; exit $LASTEXITCODE }
}

Write-TranscriptionStatus
$profileDir = if ($useRelease) { 'release' } else { 'debug' }
$daemonExe = Get-RunExe 'whatsrust' $profileDir $instanceDir
Set-Location (Get-RunDir $instanceDir)
& $daemonExe @DaemonArgs
exit $LASTEXITCODE
