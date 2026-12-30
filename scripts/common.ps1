# Shared helpers for the run-*.ps1 scripts. Dot-source it: . "$PSScriptRoot\common.ps1"

$RepoRoot = Split-Path -Parent $PSScriptRoot

# Named instances (-Instance <name>): one folder per WhatsApp number, under
# Documents\whatsrust-instances (WHATSRUST_INSTANCES_DIR overrides). The folder holds that number's
# whatsapp.db, downloads, logs, an optional .env (WHATSRUST_PORT, ...) and pilot.toml. The binaries
# are copied to <folder>\bin and run from there, so a rebuild never touches a running instance.
function Get-InstancesRoot {
    if ($env:WHATSRUST_INSTANCES_DIR) { return $env:WHATSRUST_INSTANCES_DIR }
    Join-Path ([Environment]::GetFolderPath('MyDocuments')) 'whatsrust-instances'
}

# Full path of the instance folder, or $null without -Instance. Exits when it does not exist.
function Resolve-Instance([string]$Name) {
    if (-not $Name) { return $null }
    $dir = Join-Path (Get-InstancesRoot) $Name
    if (-not (Test-Path $dir -PathType Container)) {
        Write-Host "Instance folder not found: $dir" -ForegroundColor Red
        exit 1
    }
    Write-Host "Instance: $Name ($dir)" -ForegroundColor Cyan
    (Resolve-Path $dir).Path
}

# Folder the daemon and the pilot run in: the instance folder, else the repo root.
function Get-RunDir([string]$InstanceDir) {
    if ($InstanceDir) { $InstanceDir } else { $RepoRoot }
}

# Load KEY=VALUE lines from the instance's .env, then from .env in the repo root. Variables already
# set in the shell win, then the instance's, then the repo's (shared keys such as the LLM key).
function Import-DotEnv([string]$InstanceDir) {
    $files = @()
    if ($InstanceDir) { $files += Join-Path $InstanceDir '.env' }
    $files += Join-Path $RepoRoot '.env'
    foreach ($envFile in $files) {
        if (-not (Test-Path $envFile)) { continue }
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
        Write-Host "Loaded $envFile" -ForegroundColor DarkGray
    }
}

# Running copies of <name>: the repo's builds (target\*\<name>.exe), or with an instance folder only
# that instance's copy (<folder>\bin\<name>.exe), so instances never stop each other.
function Get-RepoProcess([string]$Name, [string]$InstanceDir) {
    $prefix = if ($InstanceDir) { Join-Path $InstanceDir 'bin' } else { Join-Path $RepoRoot 'target' }
    Get-Process $Name -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "$prefix\*" }
}

# Path of the <name>.exe to run: the build in target\<profile>, or with an instance folder a copy of it
# in <folder>\bin. Call it after stopping that instance, so the copy is not locked.
function Get-RunExe([string]$Name, [string]$ProfileDir, [string]$InstanceDir) {
    $exe = Join-Path $RepoRoot "target\$ProfileDir\$Name.exe"
    if (-not $InstanceDir) { return $exe }
    $bin = Join-Path $InstanceDir 'bin'
    New-Item -ItemType Directory -Force $bin | Out-Null
    Copy-Item $exe $bin -Force
    Resume-Autostart $InstanceDir
    Join-Path $bin "$Name.exe"
}

# While a run script stops, builds and starts an instance, the autostart watcher (watch.ps1) must not
# start it again. The mark expires by itself in case the script was interrupted.
function Suspend-Autostart([string]$InstanceDir) {
    if ($InstanceDir) { Set-Content (Join-Path $InstanceDir 'autostart.hold') 'A run script is working on this instance.' }
}
function Resume-Autostart([string]$InstanceDir) {
    if ($InstanceDir) { Remove-Item (Join-Path $InstanceDir 'autostart.hold') -ErrorAction SilentlyContinue }
}
function Test-AutostartHold([string]$InstanceDir) {
    $hold = Get-Item (Join-Path $InstanceDir 'autostart.hold') -ErrorAction SilentlyContinue
    [bool]($hold -and ((Get-Date) - $hold.LastWriteTime).TotalMinutes -lt 30)
}

# Stop running copies of <name>, or explain how and exit when -Restart was not given.
function Stop-RepoProcess([string]$Name, [bool]$Restart, [string]$InstanceDir) {
    $running = Get-RepoProcess $Name $InstanceDir
    if ($running -and -not $Restart) {
        Write-Host "$Name is already running (PID $($running.Id -join ', '))." -ForegroundColor Yellow
        Write-Host 'Stop it (Ctrl+C in its window) or run again with -Restart.' -ForegroundColor Yellow
        exit 1
    }
    Suspend-Autostart $InstanceDir
    if (-not $running) { return }
    Write-Host "Stopping $Name (PID $($running.Id -join ', '))..." -ForegroundColor Yellow
    $running | Stop-Process -Force
    $running | Wait-Process -Timeout 15 -ErrorAction SilentlyContinue
}

# cargo build arguments for the daemon (tinyasr is always built in).
function Get-DaemonBuildArgs([bool]$Release) {
    $a = @('build', '-p', 'whatsrust', '--bin', 'whatsrust')
    if ($Release) { $a += '--release' }
    $a
}

# Build the pilot's web UI (crates\whatsrust-pilot\web) into web\dist, which cargo embeds in the
# binary. Without Node.js, or when the packages cannot be downloaded, the committed dist is used.
# Exits when the build itself fails.
function Build-WebUi {
    if (-not (Get-Command npm -ErrorAction SilentlyContinue)) {
        Write-Host 'Node.js not found: using the web UI already built in web\dist.' -ForegroundColor Yellow
        return
    }
    Push-Location (Join-Path $RepoRoot 'crates\whatsrust-pilot\web')
    try {
        # npm writes node_modules\.package-lock.json at the end of an install.
        $lock = Get-Item 'package-lock.json'
        $installed = Get-Item 'node_modules\.package-lock.json' -Force -ErrorAction SilentlyContinue
        if (-not $installed -or $installed.LastWriteTime -lt $lock.LastWriteTime) {
            & npm ci --no-audit --no-fund
            if ($LASTEXITCODE -ne 0) {
                Write-Host 'Could not install the web UI packages: using the one already built in web\dist.' -ForegroundColor Yellow
                return
            }
        }
        & npm run build
        if ($LASTEXITCODE -ne 0) { Write-Host 'Web UI build failed.' -ForegroundColor Red; exit $LASTEXITCODE }
    } finally {
        Pop-Location
    }
}

function Write-TranscriptionStatus {
    $auto = if ($env:TINYASR_AUTO) { $env:TINYASR_AUTO } else { $env:WHISPER_AUTO }
    if ($auto -in @('0', 'false', 'off', 'no')) {
        Write-Host 'Audio transcription: off (TINYASR_AUTO)' -ForegroundColor DarkGray
        return
    }
    $asr = $null
    if ($env:TINYASR_MODEL_PATH) {
        if (Test-Path $env:TINYASR_MODEL_PATH) { $asr = Get-Item $env:TINYASR_MODEL_PATH }
        else { Write-Host "Audio transcription: model not found at $env:TINYASR_MODEL_PATH" -ForegroundColor Red; return }
    } else {
        $dir = if ($env:TINYASR_MODEL_DIR) { $env:TINYASR_MODEL_DIR } else { Join-Path $RepoRoot 'models\tinyasr' }
        if (Test-Path $dir) {
            $asr = Get-ChildItem -Path $dir -Filter '*.tzf' -File | Sort-Object Name | Select-Object -First 1
        }
    }
    if (-not $asr) {
        Write-Host 'Audio transcription: not configured (set TINYASR_MODEL_DIR or TINYASR_MODEL_PATH in .env)' -ForegroundColor DarkGray
        return
    }
    $vad = if ($env:TINYASR_VAD_PATH) { $env:TINYASR_VAD_PATH } else { Join-Path $asr.DirectoryName 'silero_vad.onnx' }
    if (-not (Test-Path $vad)) {
        Write-Host "Audio transcription: silero_vad.onnx not found at $vad" -ForegroundColor Red
        return
    }
    $lang = if ($env:TINYASR_LANGUAGE) { $env:TINYASR_LANGUAGE } elseif ($env:WHISPER_LANGUAGE) { $env:WHISPER_LANGUAGE } else { 'auto' }
    Write-Host "Audio transcription: on (tinyasr, $($asr.Name), lang: $lang)" -ForegroundColor DarkGray
}

# Defaults shared by the daemon and the pilot.
function Set-RunDefaults([string]$InstanceDir) {
    if (-not $env:RUST_LOG) {
        $env:RUST_LOG = 'info,whatsapp_rust::pdo=debug,whatsapp_rust::history_sync=debug,whatsapp_rust::message=debug'
    }
    if (-not $env:WHATSRUST_LOG_DIR) { $env:WHATSRUST_LOG_DIR = Join-Path (Get-RunDir $InstanceDir) 'logs' }
}
