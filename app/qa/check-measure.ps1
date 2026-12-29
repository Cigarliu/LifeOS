# Run from app/ after assembling target/hardware. Never measure the runner's
# normal profile or put the synthetic artifact in the user-facing test kit.
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$fixture = Join-Path $root 'target/fixture'
$history = Join-Path $fixture 'LifeOS/Rewind/history.db'
$binary = (Resolve-Path (Join-Path $root 'target/hardware/LifeOS-QA.exe')).Path
$output = Join-Path $fixture 'LifeOS-050-results.html'
$destination = Join-Path $root 'target/ci-measurement.html'
if (Test-Path -LiteralPath $fixture) {throw 'Refusing to reuse an existing test profile'}
$previousTarget = $env:CARGO_TARGET_DIR
Push-Location -LiteralPath $root
try {
    $env:CARGO_TARGET_DIR = Join-Path $root 'target/acceptance'
    cargo test --release --locked --features acceptance --bin lifeos resident::measurement_fixture -- --exact --ignored --nocapture
    if ($LASTEXITCODE) {throw 'Encrypted fixture generation failed'}
    $hash = (Get-FileHash -LiteralPath $history -Algorithm SHA256).Hash
    $options = [System.Diagnostics.ProcessStartInfo]::new()
    $options.FileName = $binary
    $options.WorkingDirectory = $fixture
    $options.UseShellExecute = $false
    $options.ArgumentList.Add('--measure')
    $options.Environment['LOCALAPPDATA'] = $fixture
    $process = [System.Diagnostics.Process]::Start($options)
    try {
        if (!$process.WaitForExit(195000)) {
            $process.Kill($true)
            [void]$process.WaitForExit(10000)
            throw 'Native benchmark timed out'
        }
        if ($process.ExitCode -ne 0) {throw "Native benchmark exited with code $($process.ExitCode)"}
    } finally { $process.Dispose() }
    if ((Get-FileHash -LiteralPath $history -Algorithm SHA256).Hash -ne $hash) {
        throw 'Read-only benchmark modified history.db'
    }
    if ((Test-Path -LiteralPath "$history-wal") -and (Get-Item -LiteralPath "$history-wal").Length) {
        throw 'Read-only benchmark left writes in SQLite WAL'
    }
    $html = [IO.File]::ReadAllText($output, [Text.UTF8Encoding]::new($false,$true))
    foreach ($expected in @('已完成双屏实测','最长双屏重叠 1860.0 s','回放循环 0 次',
        '就绪 · 6 个样本','随机定位 · 20 个样本','双屏拖动 · 40 个样本',
        '双屏均变化的拖动步数</td><td>40 / 40','播放 UI 间隔','60× 双屏同步换画')) {
        if (!$html.Contains($expected)) {throw "Missing benchmark evidence for $expected"}
    }
    foreach ($pair in @(@('随机定位',20),@('双屏拖动',40))) {
        $series = [regex]::Match($html,('<summary>' + $pair[0] + ' · [^<]+</summary>([^<]+)</details>'))
        $values = @($series.Groups[1].Value.Trim() -split '\s+')
        if (!$series.Success -or $values.Count -ne $pair[1] -or
            ($values | Where-Object {$_ -notmatch '^\d+\.\d{3}$' -or [double]$_ -le 0})) {
            throw 'Invalid sequence of native measurements'
        }
    }
    if ($html -match 'SecretFixture|history\.db|\d{13}|[a-z]:[\\/]|data:|https?://|<(img|video|canvas|script|iframe)\b' -or
        $html.Contains($fixture) -or $html.Contains($root)) {
        throw 'The report leaked source content or included non-numeric media'
    }
    Move-Item -LiteralPath $output -Destination $destination -Force
    Write-Host 'Synthetic dual AVC benchmark completed. History hash unchanged. Hardware gates remain device-specific.'
} finally {
    $env:CARGO_TARGET_DIR = $previousTarget
    Pop-Location
    if (Test-Path -LiteralPath $fixture) {Remove-Item -LiteralPath $fixture -Recurse -Force}
}
