param(
    [string]$Executable = "$PSScriptRoot/../src-tauri/target/debug/reel.exe"
)

$ErrorActionPreference = 'Stop'
$appProcess = $null
$pipe = $null
$writer = $null
$reader = $null
$mediaPath = Join-Path ([IO.Path]::GetTempPath()) ("reel-smoke-" + [guid]::NewGuid() + '.wav')
$profilePath = Join-Path ([IO.Path]::GetTempPath()) ("reel-smoke-profile-" + [guid]::NewGuid())
$previousConfig = $env:REEL_CONFIG_DIR
$previousWebview = $env:WEBVIEW2_USER_DATA_FOLDER

try {
    $audio = [IO.BinaryWriter]::new([IO.File]::Create($mediaPath))
    try {
        $samples = 16000
        $audio.Write([Text.Encoding]::ASCII.GetBytes('RIFF'))
        $audio.Write([int](36 + $samples * 2))
        $audio.Write([Text.Encoding]::ASCII.GetBytes('WAVEfmt '))
        $audio.Write([int]16)
        $audio.Write([int16]1)
        $audio.Write([int16]1)
        $audio.Write([int]8000)
        $audio.Write([int]16000)
        $audio.Write([int16]2)
        $audio.Write([int16]16)
        $audio.Write([Text.Encoding]::ASCII.GetBytes('data'))
        $audio.Write([int]($samples * 2))
        $audio.Write([byte[]]::new($samples * 2))
    } finally { $audio.Dispose() }

    $resolvedExecutable = (Resolve-Path -LiteralPath $Executable).Path
    $env:REEL_CONFIG_DIR = Join-Path $profilePath 'native'
    $env:WEBVIEW2_USER_DATA_FOLDER = Join-Path $profilePath 'webview'
    try {
        $appProcess = Start-Process -FilePath $resolvedExecutable -ArgumentList '--quiet', ('"' + $mediaPath + '"') -PassThru -WindowStyle Hidden
    } finally {
        $env:REEL_CONFIG_DIR = $previousConfig
        $env:WEBVIEW2_USER_DATA_FOLDER = $previousWebview
    }
    $pipe = [IO.Pipes.NamedPipeClientStream]::new('.', "reel-$($appProcess.Id)", [IO.Pipes.PipeDirection]::InOut)
    $pipe.Connect(30000)
    $writer = [IO.StreamWriter]::new($pipe, [Text.UTF8Encoding]::new($false), 1024, $true)
    $writer.AutoFlush = $true
    $reader = [IO.StreamReader]::new($pipe, [Text.Encoding]::UTF8, $false, 1024, $true)

    function Read-MpvProperty([string]$Name) {
        $request = @{ command = @('get_property', $Name); request_id = 1 } | ConvertTo-Json -Compress
        $writer.WriteLine($request)
        do {
            $pending = $reader.ReadLineAsync()
            if (-not $pending.Wait(5000)) { throw "mpv did not answer $Name" }
            if ($null -eq $pending.Result) { throw 'mpv closed its control pipe' }
            $response = $pending.Result | ConvertFrom-Json
        } while ($response.request_id -ne 1)
        return $response.data
    }

    $deadline = [DateTime]::UtcNow.AddSeconds(20)
    do {
        $openedPath = Read-MpvProperty 'path'
        $duration = Read-MpvProperty 'duration'
        if ($openedPath -eq $mediaPath -and $null -ne $duration) { break }
        Start-Sleep -Milliseconds 100
    } while ([DateTime]::UtcNow -lt $deadline)
    if ($openedPath -ne $mediaPath) { throw "The bundled frontend did not open the command-line media file. mpv path: $openedPath" }
    if ($null -eq $duration -or [Math]::Abs($duration - 2) -gt 0.1) { throw "Unexpected media duration: $duration" }
    Add-Type -Namespace ReelSmoke -Name Window -MemberDefinition @'
    [System.Runtime.InteropServices.DllImport("user32.dll")]
    public static extern bool IsWindow(System.IntPtr hwnd);
    [System.Runtime.InteropServices.DllImport("user32.dll")]
    public static extern bool IsWindowVisible(System.IntPtr hwnd);
'@
    $hwnd = [IntPtr][long](Read-MpvProperty 'options/wid')
    if (-not [ReelSmoke.Window]::IsWindow($hwnd)) { throw 'mpv did not receive a valid Reel window handle' }
    if ([ReelSmoke.Window]::IsWindowVisible($hwnd)) { throw 'Reel showed its main window in quiet mode' }
    Write-Output 'PASS: Rust startup -> mpv loadfile; duration = 2 seconds'
    Write-Output 'PASS: startup in quiet mode keeps the window hidden'

    $engines = @(Get-CimInstance Win32_Process -Filter "ParentProcessId = $($appProcess.Id) AND Name = 'mpv.exe'" |
        ForEach-Object { Get-Process -Id $_.ProcessId })
    if ($engines.Count -eq 0) { throw 'Reel did not start mpv as its child' }
    Stop-Process -Id $appProcess.Id -Force
    foreach ($engine in $engines) {
        if (-not $engine.WaitForExit(5000)) {
            Stop-Process -Id $engine.Id -Force
            throw "mpv $($engine.Id) outlived a force-killed Reel"
        }
    }
    Write-Output 'PASS: force-killing Reel also ends mpv'
} finally {
    if ($writer) { $writer.Dispose() }
    if ($reader) { $reader.Dispose() }
    if ($pipe) { $pipe.Dispose() }
    if ($appProcess -and -not $appProcess.HasExited) {
        $appProcess.Refresh()
        $null = $appProcess.CloseMainWindow()
        if (-not $appProcess.WaitForExit(5000)) {
            Get-CimInstance Win32_Process -Filter "ParentProcessId = $($appProcess.Id)" | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
            Stop-Process -Id $appProcess.Id -Force -ErrorAction SilentlyContinue
        }
    }
    Remove-Item -LiteralPath $mediaPath -ErrorAction SilentlyContinue
    for ($attempt = 0; $attempt -lt 20 -and (Test-Path -LiteralPath $profilePath); $attempt++) {
        Remove-Item -LiteralPath $profilePath -Recurse -Force -ErrorAction SilentlyContinue
        if (Test-Path -LiteralPath $profilePath) { Start-Sleep -Milliseconds 250 }
    }
}
