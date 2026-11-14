$ErrorActionPreference = 'Stop'
Push-Location "$PSScriptRoot/.."
try {
    $languages = @{
        '.rs' = 'Rust'
        '.ts' = 'TypeScript'; '.tsx' = 'TypeScript'
        '.js' = 'JavaScript'; '.jsx' = 'JavaScript'; '.mjs' = 'JavaScript'
        '.ps1' = 'PowerShell'; '.sh' = 'Shell'; '.py' = 'Python'
        '.css' = 'CSS'; '.html' = 'HTML'
    }
    $totals = @{}
    $files = @(& git -c core.quotepath=false ls-files --cached --others --exclude-standard)
    if ($LASTEXITCODE -ne 0) { throw 'Could not list repository files' }
    foreach ($file in $files) {
        if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { continue }
        $language = $languages[[IO.Path]::GetExtension($file)]
        if ($language) {
            $totals[$language] += (Get-Item -LiteralPath $file).Length
        }
        if ($file -like 'ui/*' -and [IO.Path]::GetExtension($file) -in '.ts', '.tsx') {
            throw "TypeScript application source remains: $file"
        }
    }
    $all = ($totals.Values | Measure-Object -Sum).Sum
    $totals.GetEnumerator() | Sort-Object Value -Descending | ForEach-Object {
        '{0}: {1} bytes' -f $_.Key, $_.Value
    }
    if ($totals['Rust'] -le $all / 2) { throw 'Rust must exceed all other source languages combined' }
    $config = Get-Content src-tauri/tauri.conf.json -Raw | ConvertFrom-Json
    if ($config.build.beforeBuildCommand -notmatch '^trunk build' -or $config.build.beforeBuildCommand -match 'npm|vite|tsc') {
        throw 'Release assets must build from Rust with Trunk'
    }
    Write-Output ('PASS: Rust is {0:N1}% of source bytes; no TypeScript UI; release uses Trunk' -f (100 * $totals['Rust'] / $all))
} finally {
    Pop-Location
}
