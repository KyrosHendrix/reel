$ErrorActionPreference = 'Stop'
$gate = Join-Path $PSScriptRoot 'check-rust.ps1'
$fixture = Join-Path $PSScriptRoot ("../ui/rust-gate-" + [guid]::NewGuid())
$tool = Join-Path $PSScriptRoot ("rust-gate-" + [guid]::NewGuid())
try {
    & pwsh -NoProfile -File $gate
    if ($LASTEXITCODE -ne 0) { throw 'The actual Rust tree must pass' }

    [IO.File]::WriteAllText("$fixture.ts", 'export const unexpected = true;')
    & pwsh -NoProfile -File $gate *> $null
    if ($LASTEXITCODE -eq 0) { throw 'The gate accepted TypeScript application source' }
    Remove-Item -LiteralPath "$fixture.ts"

    [IO.File]::WriteAllText("$tool.ts", 'export const unexpected = true;')
    & pwsh -NoProfile -File $gate *> $null
    if ($LASTEXITCODE -eq 0) { throw 'The gate accepted a TypeScript developer script' }
    Remove-Item -LiteralPath "$tool.ts"

    [IO.File]::WriteAllText("$fixture.css", ('x' * 1000000))
    & pwsh -NoProfile -File $gate *> $null
    if ($LASTEXITCODE -eq 0) { throw 'The gate accepted a non-Rust source majority' }
    Write-Output 'PASS: 4 language-gate checks, including all three rejection cases'
} finally {
    Remove-Item -LiteralPath "$fixture.ts", "$fixture.css", "$tool.ts" -ErrorAction SilentlyContinue
}
