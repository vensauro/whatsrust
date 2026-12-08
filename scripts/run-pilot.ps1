<#
.SYNOPSIS
    Build and run whatsrust-pilot, with the variables from `.env` loaded.

.DESCRIPTION
    The web UI (HTML/JS/CSS) is embedded in the binary, so the pilot must be rebuilt to pick
    up UI changes; this script always builds first (unless -NoBuild).
    To run the daemon and the pilot together, use run.ps1.

.EXAMPLE
    .\scripts\run-pilot.ps1             # build and run with pilot.toml
    .\scripts\run-pilot.ps1 -Restart    # stop a running pilot first
    .\scripts\run-pilot.ps1 -Config other.toml
#>
param(
    [string]$Config = 'pilot.toml',
    [switch]$NoBuild,
    [switch]$Restart,
    [Parameter(ValueFromRemainingArguments = $true)][string[]]$PilotArgs
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\common.ps1"
Set-Location $RepoRoot

Import-DotEnv
Set-RunDefaults
Stop-RepoProcess 'whatsrust-pilot' $Restart

if (-not $NoBuild) {
    & cargo build -p whatsrust-pilot
    if ($LASTEXITCODE -ne 0) { Write-Host 'Build failed.' -ForegroundColor Red; exit $LASTEXITCODE }
}

$cmd = if ($PilotArgs) { $PilotArgs } else { @('run') }
& (Join-Path $RepoRoot 'target\debug\whatsrust-pilot.exe') --config $Config @cmd
exit $LASTEXITCODE
