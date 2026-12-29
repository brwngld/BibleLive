$ErrorActionPreference = "Stop"

$projectRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
Push-Location $projectRoot
try {
    npm ci
    if ($LASTEXITCODE -ne 0) {
        throw "npm ci failed with exit code $LASTEXITCODE"
    }

    npx tauri build --bundles nsis
    if ($LASTEXITCODE -ne 0) {
        throw "Tauri installer build failed with exit code $LASTEXITCODE"
    }

    $version = (Get-Content -Raw "src-tauri\tauri.conf.json" | ConvertFrom-Json).version
    $installer = Join-Path $projectRoot "src-tauri\target\release\bundle\nsis\BibleLive_${version}_x64-setup.exe"
    if (-not (Test-Path -LiteralPath $installer)) {
        throw "Expected installer was not created: $installer"
    }

    Get-Item -LiteralPath $installer | Select-Object FullName, Length, LastWriteTime
    Get-FileHash -LiteralPath $installer -Algorithm SHA256
}
finally {
    Pop-Location
}
