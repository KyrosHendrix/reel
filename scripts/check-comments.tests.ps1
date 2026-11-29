$ErrorActionPreference = 'Stop'
$gate = Join-Path $PSScriptRoot 'check-comments.ps1'
$prefix = Join-Path $PSScriptRoot ("comment-gate-" + [guid]::NewGuid())
$cases = @(
    @{ Extension = '.rs'; Content = "fn main() {`n// comment`n}" }
    @{ Extension = '.ts'; Content = "const value = 1; // comment`n" }
    @{ Extension = '.js'; Content = "/* block */`nconst value = 1;`n" }
    @{ Extension = '.css'; Content = "body { /* comment */ color: #fff; }`n" }
    @{ Extension = '.html'; Content = "<!-- comment --><div></div>`n" }
    @{ Extension = '.ps1'; Content = "# comment`nWrite-Output 'hi'`n" }
    @{ Extension = '.toml'; Content = "key = 1 # comment`n" }
)
$created = [Collections.Generic.List[string]]::new()
try {
    & pwsh -NoProfile -File $gate
    if ($LASTEXITCODE -ne 0) { throw 'The clean repository must pass the comment lint' }

    foreach ($case in $cases) {
        $path = "$prefix$($case.Extension)"
        $created.Add($path)
        [IO.File]::WriteAllText($path, $case.Content)
        & pwsh -NoProfile -File $gate *> $null
        if ($LASTEXITCODE -eq 0) { throw "The comment lint accepted a comment in $($case.Extension)" }
        Remove-Item -LiteralPath $path
    }

    $cleanPath = "$prefix-clean.rs"
    $created.Add($cleanPath)
    [IO.File]::WriteAllText($cleanPath, 'fn demo() { let _ = "https://example.com/*ok*/"; let _ = r#"// ok"#; }')
    & pwsh -NoProfile -File $gate *> $null
    if ($LASTEXITCODE -ne 0) { throw 'The comment lint rejected comment-like text inside string literals' }
    Remove-Item -LiteralPath $cleanPath

    Write-Output ("PASS: {0} comment-lint checks, including {1} rejection cases and string-literal immunity" -f ($cases.Count + 2), $cases.Count)
} finally {
    foreach ($path in $created) {
        Remove-Item -LiteralPath $path -ErrorAction SilentlyContinue
    }
}
