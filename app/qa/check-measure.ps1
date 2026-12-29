# Run from app/ after assembling target/hardware. Never measure the runner's
# normal profile or put the synthetic artifact in the user-facing test kit.
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$fixture = Join-Path $root 'target/fixture'
$history = Join-Path $fixture 'LifeOS/Rewind/history.db'
$binary = (Resolve-Path (Join-Path $root 'target/hardware/LifeOS-QA.exe')).Path
$output = Join-Path $fixture 'LifeOS-052-results.html'
$destination = Join-Path $root 'target/ci-measurement.html'
if (Test-Path -LiteralPath $fixture) {throw 'Refusing to reuse an existing test profile'}
$previousTarget = $env:CARGO_TARGET_DIR
$backgroundCheck = $null
Push-Location -LiteralPath $root
try {
    # Run the two-minute OS counter check alongside the isolated playback tests.
    $backgroundCheck = Start-Process -FilePath python -ArgumentList 'qa/check-background.py' -NoNewWindow -PassThru
    $env:CARGO_TARGET_DIR = Join-Path $root 'target/acceptance'
    cargo test --release --locked --features acceptance --bin lifeos resident::measurement_fixture -- --exact --ignored --nocapture
    if ($LASTEXITCODE) {throw 'Encrypted fixture generation failed'}
    $hash = (Get-FileHash -LiteralPath $history -Algorithm SHA256).Hash
    $options = [System.Diagnostics.ProcessStartInfo]::new()
    $options.FileName = $binary
    $options.WorkingDirectory = $fixture
    $options.UseShellExecute = $false
    $options.Environment['LOCALAPPDATA'] = $fixture
    function Invoke-LifeOSTest([string]$argument) {
        $options.ArgumentList.Clear()
        $options.ArgumentList.Add($argument)
        $process = [System.Diagnostics.Process]::Start($options)
        try {
            if (!$process.WaitForExit(206000)) {
                $process.Kill($true)
                [void]$process.WaitForExit(10000)
                throw "Timed out $argument"
            }
            if ($process.ExitCode -ne 0) {throw "$argument exited with code $($process.ExitCode)"}
        } finally { $process.Dispose() }
    }
    Invoke-LifeOSTest '--background-test'
    Invoke-LifeOSTest '--measure'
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
    Invoke-LifeOSTest '--stress'
    $stress = Join-Path $fixture 'LifeOS-052-stress.html'
    $report = [IO.File]::ReadAllText($stress, [Text.UTF8Encoding]::new($false,$true))
    foreach ($expected in @('已完成双屏实测','最长双屏重叠 1860.0 s','就绪 · 100 个样本','时间轴就绪 · 100 个样本','双屏拖动 · 40 个样本','隔离压力测试','DPAPI 解密均值','双屏拖动私有提交峰值','持续回放私有提交峰值','解码回退重试','顺序续解','相对逐帧重解少送')) {
        if (!$report.Contains($expected)) {throw "Missing stress evidence for $expected"}
    }
    if ((Get-FileHash -LiteralPath $history -Algorithm SHA256).Hash -ne $hash) {throw 'Isolation violated'}
    Move-Item -LiteralPath $stress -Destination (Join-Path $root 'target/ci-stress.html') -Force
    if (!$backgroundCheck.WaitForExit(180000)) {throw 'Background launcher test timed out'}
    if ($backgroundCheck.ExitCode -ne 0) {throw "Background launcher failed ($($backgroundCheck.ExitCode))"}
    Write-Host 'Synthetic dual AVC benchmark completed. History hash unchanged. Hardware gates remain device-specific.'
} finally {
    if ($null -ne $backgroundCheck) {
        if (!$backgroundCheck.HasExited) { $backgroundCheck.Kill($true) }
        $backgroundCheck.Dispose()
    }
    $env:CARGO_TARGET_DIR = $previousTarget
    Pop-Location
    if (Test-Path -LiteralPath $fixture) {Remove-Item -LiteralPath $fixture -Recurse -Force}
}
