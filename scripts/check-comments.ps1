$ErrorActionPreference = 'Stop'
Push-Location "$PSScriptRoot/.."
try {
    & cargo test --manifest-path src-tauri/Cargo.toml --test no_comments --quiet
    if ($LASTEXITCODE -ne 0) {
        throw 'Repository comment lint failed'
    }
    Write-Output 'PASS: repository contains no code comments'
} finally {
    Pop-Location
}
