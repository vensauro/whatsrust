<#
.SYNOPSIS
    Build and run whatsrust-pilot, with the variables from `.env` loaded.

.DESCRIPTION
    The web UI (Svelte, crates\whatsrust-pilot\web) is embedded in the binary, so both must be
    rebuilt to pick up UI changes; this script always builds them first (unless -NoBuild).
    With -Instance <name>, runs in Documents\whatsrust-instances\<name>, with that folder's
    pilot.toml (unless -Config) and .env; -Restart stops only that instance's pilot.
    To run the daemon and the pilot together, use run.ps1.

.EXAMPLE
    .\scripts\run-pilot.ps1             # build and run with pilot.toml
    .\scripts\run-pilot.ps1 -Restart    # stop a running pilot first
    .\scripts\run-pilot.ps1 -Config other.toml
    .\scripts\run-pilot.ps1 -Instance comercial
#>
param(
    [string]$Instance,
    [string]$Config = 'pilot.toml',
    [switch]$NoBuild,
    [switch]$Release,
    [switch]$DebugBuild,
    [switch]$Restart,
    [Parameter(ValueFromRemainingArguments = $true)][string[]]$PilotArgs
)

$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\common.ps1"
Set-Location $RepoRoot
$instanceDir = Resolve-Instance $Instance

Import-DotEnv $instanceDir
Set-RunDefaults $instanceDir
Stop-RepoProcess 'whatsrust-pilot' $Restart $instanceDir

$useRelease = -not $DebugBuild
if (-not $NoBuild) {
    Build-WebUi
    $pilotArgs = @('build', '-p', 'whatsrust-pilot')
    if ($useRelease) { $pilotArgs += '--release' }
    & cargo @pilotArgs
    if ($LASTEXITCODE -ne 0) { Write-Host 'Build failed.' -ForegroundColor Red; exit $LASTEXITCODE }
}

$profileDir = if ($useRelease) { 'release' } else { 'debug' }
$pilotExe = Get-RunExe 'whatsrust-pilot' $profileDir $instanceDir
Set-Location (Get-RunDir $instanceDir)
# [string[]]: an `if` returning a one-item array yields a bare string, and splatting a
# string passes only its first character ("r" instead of "run").
[string[]]$cmd = if ($PilotArgs) { $PilotArgs } else { @('run') }
& $pilotExe --config $Config @cmd
exit $LASTEXITCODE
