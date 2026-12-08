<#
.SYNOPSIS
    Build and run whatsrust-pilot, with the variables from `.env` loaded.

.DESCRIPTION
    The web UI (HTML/JS/CSS) is embedded in the binary, so the pilot must be rebuilt to pick
    up UI changes; this script always builds first (unless -NoBuild).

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
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$envFile = Join-Path $root '.env'
if (Test-Path $envFile) {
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
}
if (-not $env:RUST_LOG) { $env:RUST_LOG = 'info' }

$running = Get-Process whatsrust-pilot -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$root\target\*" }
if ($running) {
    if (-not $Restart) {
        Write-Host "whatsrust-pilot is already running (PID $($running.Id -join ', '))." -ForegroundColor Yellow
        Write-Host "Stop it (Ctrl+C in its window) or run again with -Restart." -ForegroundColor Yellow
        exit 1
    }
    Write-Host "Stopping running pilot (PID $($running.Id -join ', '))..." -ForegroundColor Yellow
    $running | Stop-Process -Force
    $running | Wait-Process -Timeout 15 -ErrorAction SilentlyContinue
}

if (-not $NoBuild) {
    & cargo build -p whatsrust-pilot
    if ($LASTEXITCODE -ne 0) { Write-Host 'Build failed.' -ForegroundColor Red; exit $LASTEXITCODE }
}

$cmd = if ($PilotArgs) { $PilotArgs } else { @('run') }
& (Join-Path $root 'target\debug\whatsrust-pilot.exe') --config $Config @cmd
exit $LASTEXITCODE
