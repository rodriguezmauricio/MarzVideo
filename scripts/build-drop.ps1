# Builds Marz Recorder for another PC (his wife's, 16 Dec) into publish\: marz-recorder.exe, ffmpeg.exe, ffprobe.exe
# (and any DLLs a shared FFmpeg build needs). marzos-desktop's scripts/share-recorder.ps1 runs this and copies publish\
# into the shared Google Drive folder; MarzOS Desktop on her PC installs it from there.
#
#   ./scripts/build-drop.ps1             # tests, then the release build
#   ./scripts/build-drop.ps1 -SkipTests  # build only
#
# Always `tauri build`, never a bare `cargo build --release`: only the Tauri CLI links the VC++ runtime statically, so
# the exe runs on a PC without the Visual C++ Redistributable. --no-bundle: no installer, just the exe.
# Any failed step stops the script with an error, and publish\ keeps the last good build.
param([switch]$SkipTests)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$out = Join-Path $root 'publish'
$stage = Join-Path $root 'publish.new'

function Step($name, [scriptblock]$block) {
    Write-Host "== $name"
    $was = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'   # tools write progress to stderr; judge them by exit code only
    try { & $block 2>&1 | ForEach-Object { "$_" } | Write-Host }
    finally { $ErrorActionPreference = $was }
    if ($LASTEXITCODE -ne 0) { throw "$name failed (exit $LASTEXITCODE)" }
}

Push-Location $root
try {
    Step 'pnpm install' { pnpm install --frozen-lockfile }
    if (-not $SkipTests) {
        Step 'tests' { pnpm test }
        Step 'typecheck' { pnpm typecheck }
    }
    Step 'tauri build' { pnpm --filter '@marz/desktop' tauri build --no-bundle }

    $exe = Join-Path $root 'target\release\marz-desktop.exe'
    if (-not (Test-Path $exe)) { throw "the build finished but $exe is missing" }

    # FFmpeg: MARZ_FFMPEG, else the one on PATH (the app looks for it beside its exe on the other PC).
    $ffmpeg = if ($env:MARZ_FFMPEG) { $env:MARZ_FFMPEG } else { (Get-Command ffmpeg.exe -ErrorAction SilentlyContinue).Source }
    if (-not $ffmpeg -or -not (Test-Path $ffmpeg)) { throw 'ffmpeg.exe not found (set MARZ_FFMPEG or put it on PATH)' }
    $ffdir = Split-Path $ffmpeg
    $ffprobe = Join-Path $ffdir 'ffprobe.exe'
    if (-not (Test-Path $ffprobe)) { throw "ffprobe.exe not found beside $ffmpeg" }
    $version = (& $ffmpeg -hide_banner -version 2>$null | Select-Object -First 1)
    Write-Host "FFmpeg: $version"

    if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
    New-Item -ItemType Directory -Path $stage | Out-Null
    Copy-Item $exe (Join-Path $stage 'marz-recorder.exe')
    Copy-Item $ffmpeg (Join-Path $stage 'ffmpeg.exe')
    Copy-Item $ffprobe (Join-Path $stage 'ffprobe.exe')
    # A shared FFmpeg build (avcodec-*.dll beside it) needs its DLLs too; a static build has none.
    Get-ChildItem $ffdir -Filter '*.dll' -File | ForEach-Object { Copy-Item $_.FullName (Join-Path $stage $_.Name) }

    # Leak check: nothing personal goes to the shared folder (logins, keys).
    $bad = Get-ChildItem $stage -Recurse -File | Where-Object { $_.Name -match '^(auth\.json|\.credentials.*|.*\.env)$' }
    if ($bad) { throw "refusing to publish: $($bad.Name -join ', ')" }
    $hit = Get-ChildItem $stage -File -Filter '*.exe' | Where-Object { Select-String -Path $_.FullName -Pattern 'sk-ant-[A-Za-z0-9_-]{20,}' -Quiet }
    if ($hit) { throw "refusing to publish: an API key is baked into $($hit.Name -join ', ')" }

    if (Test-Path $out) { Remove-Item $out -Recurse -Force }
    Move-Item $stage $out
    $commit = (git -C $root rev-parse --short HEAD 2>$null | Out-String).Trim()
    Set-Content (Join-Path $out 'commit.txt') $commit -Encoding ASCII
    Write-Host "Built $commit into $out"
}
finally { Pop-Location }
