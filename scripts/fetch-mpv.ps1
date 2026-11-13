# Downloads the latest portable mpv build into src-tauri/mpv (the playback engine Reel drives).
$ErrorActionPreference = 'Stop'
$dest = Join-Path $PSScriptRoot '..\src-tauri\mpv'
$release = curl.exe -s -H 'User-Agent: curl' https://api.github.com/repos/shinchiro/mpv-winbuild-cmake/releases/latest | ConvertFrom-Json
$asset = $release.assets | Where-Object { $_.name -match '^mpv-x86_64-\d' } | Select-Object -First 1
if (-not $asset) { throw 'No mpv x86_64 asset in the latest release' }
New-Item -ItemType Directory -Force $dest | Out-Null
$archive = Join-Path $env:TEMP $asset.name
curl.exe -sL -o $archive $asset.browser_download_url
tar -xf $archive -C $dest
Remove-Item $archive
if (-not (Test-Path (Join-Path $dest 'mpv.exe'))) { throw 'mpv.exe missing after extraction' }
& (Join-Path $dest 'mpv.exe') --version | Select-Object -First 1
