$ErrorActionPreference = 'Stop'
$dest = Join-Path $PSScriptRoot '..\src-tauri\mpv'
$response = curl.exe -fsSL -H 'User-Agent: curl' https://api.github.com/repos/shinchiro/mpv-winbuild-cmake/releases/latest
if ($LASTEXITCODE -ne 0) { throw "Could not read the latest mpv release (curl exit code $LASTEXITCODE)" }
$release = $response | ConvertFrom-Json
$asset = $release.assets | Where-Object { $_.name -match '^mpv-x86_64-\d' } | Select-Object -First 1
if (-not $asset) { throw 'No mpv x86_64 asset in the latest release' }
New-Item -ItemType Directory -Force $dest | Out-Null
$archive = Join-Path ([IO.Path]::GetTempPath()) $asset.name
try {
    curl.exe -fsSL -o $archive $asset.browser_download_url
    if ($LASTEXITCODE -ne 0) { throw "Could not download $($asset.name) (curl exit code $LASTEXITCODE)" }
    if ($asset.digest -notmatch '^sha256:([0-9a-fA-F]{64})$') { throw "$($asset.name) has no published SHA-256 digest" }
    $expected = $Matches[1]
    $actual = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash
    if ($actual -ne $expected) { throw "$($asset.name) does not match its published SHA-256 digest" }
    tar -xf $archive -C $dest
    if ($LASTEXITCODE -ne 0) { throw "Could not extract $($asset.name) (tar exit code $LASTEXITCODE)" }
} finally {
    Remove-Item -LiteralPath $archive -ErrorAction SilentlyContinue
}
if (-not (Test-Path (Join-Path $dest 'mpv.exe'))) { throw 'mpv.exe missing after extraction' }
& (Join-Path $dest 'mpv.exe') --version | Select-Object -First 1
