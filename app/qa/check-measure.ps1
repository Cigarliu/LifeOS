# Run from app/ after assembling target/hardware. Never measure the runner's
# normal profile or put the synthetic artifact in the user-facing test kit.
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$fixture = Join-Path $root 'target/fixture'
$history = Join-Path $fixture 'LifeOS/Rewind/history.db'
$binary = (Resolve-Path (Join-Path $root 'target/hardware/LifeOS-QA.exe')).Path
$output = Join-Path $fixture 'LifeOS-100-rc2-results.html'
$destination = Join-Path $root 'target/ci-measurement.html'
if (Test-Path -LiteralPath $fixture) {throw 'Refusing to reuse an existing test profile'}
$previousTarget = $env:CARGO_TARGET_DIR
$backgroundCheck = $null
function Read-LifeOSMetric([string]$document, [string]$label) {
    $field = [regex]::Match($document, ('<td>' + [regex]::Escape($label) + '</td><td>(\d+(?:\.\d+)?) '))
    if (!$field.Success) {throw "Missing numeric metric $label"}
    return [double]::Parse($field.Groups[1].Value, [cultureinfo]::InvariantCulture)
}
function Read-LifeOSSeries([string]$document, [string]$label, [int]$count) {
    $sequence = [regex]::Match($document, ('<summary>' + [regex]::Escape($label) + ' · ' + $count + ' 个样本（(?:ms|MiB)）</summary>([^<]+)</details>'))
    $items = @($sequence.Groups[1].Value.Trim() -split '\s+')
    if (!$sequence.Success -or $items.Count -ne $count) {throw "Missing series $label"}
    foreach ($item in $items) {
        if ($item -notmatch '^\d+\.\d{3}$') {throw "Invalid sample in $label"}
        [double]::Parse($item, [cultureinfo]::InvariantCulture)
    }
}
function Assert-LifeOSPlayback([string]$document) {
    if ($document -match 'SecretFixture|history\.db|\d{13}|[a-z]:[\\/]|data:|https?://|<(img|video|canvas|script|iframe)\b' -or
        $document.Contains($fixture) -or $document.Contains($root)) {
        throw 'The report leaked source content or included non-numeric media'
    }
    if (!$document.Contains('LifeOS 1.0.0-rc.2') -or !$document.Contains('回放循环 0 次')) {
        throw 'Unexpected version or fixture wrap'
    }
    if (!$document.Contains('≤ 10,485,760') -or $document.Contains('≤ 5,532,160')) {
        throw '0.6 measurement budget must match the 10 MiB packaging gate'
    }
    # Both CI sources are regular two-second, synchronized tracks. Verify
    # presented pairs, not just UI submits or prefetch completions. Absolute
    # performance limits still belong to hardware runs, not WARP.
    $pairs = Read-LifeOSMetric $document '双屏同步换画次数'
    $seconds = Read-LifeOSMetric $document '持续播放时长'
    $rate = Read-LifeOSMetric $document '60× 双屏同步换画'
    $ceiling = Read-LifeOSMetric $document '素材时间戳更新上限'
    $issued = Read-LifeOSMetric $document '播放预取'
    $published = Read-LifeOSMetric $document '到期呈现'
    $late = Read-LifeOSMetric $document '延迟超过一个采样周期'
    $skips = Read-LifeOSMetric $document '追赶时跳过过期目标'
    if ($seconds -lt 30 -or $pairs -le 0 -or $rate -gt $ceiling -or
        [math]::Abs($pairs / $seconds - $rate) -gt 0.02 -or
        $issued -le 0 -or $published -le 0 -or $published -gt $issued -or
        $late -gt $published -or $skips -gt $issued -or
        (Read-LifeOSMetric $document '主屏实际换画') -ne $rate -or
        (Read-LifeOSMetric $document '副屏实际换画') -ne $rate) {
        throw 'Inconsistent playback counters'
    }
    $gaps = @(Read-LifeOSSeries $document '同步换画间隔' $pairs)
    $tail = Read-LifeOSMetric $document '末次同步换画至测量结束'
    $total = ($gaps | Measure-Object -Sum).Sum + $tail
    if (@($gaps | Where-Object {$_ -le 0}).Count -or [math]::Abs($total - 1000 * $seconds) -gt 6) {
        throw 'Invalid pair intervals'
    }
    foreach ($label in @('播放成功取帧请求','播放实际输入压缩包','播放每请求 · 总耗时 P95','60× 回放 CPU','同步换画间隔 P95')) {
        if ((Read-LifeOSMetric $document $label) -le 0) {throw "Invalid playback measurement $label"}
    }
    $created = Read-LifeOSMetric $document '播放新建纹理'
    $reused = Read-LifeOSMetric $document '播放复用纹理'
    $peak = Read-LifeOSMetric $document '纹理缓存及输出峰值'
    if ($created + $reused -le 0 -or $peak -le 0 -or $peak -gt 96) {throw 'Unexpected texture accounting'}
    $offsets = @(Read-LifeOSSeries $document '私有提交采样偏移' 31)
    $privateMiB = @(Read-LifeOSSeries $document '回放逐秒私有提交' 31)
    $high = Read-LifeOSMetric $document '持续回放私有提交峰值'
    for ($i = 0; $i -le 30; ++$i) {
        if ($privateMiB[$i] -le 0 -or $privateMiB[$i] -gt $high + 0.01 -or
            $offsets[$i] -lt $i * 1000 -or $offsets[$i] -ge ($i + 1) * 1000) {
            throw "Missing or inconsistent process memory sample $i"
        }
    }
    if ([math]::Abs($privateMiB[0] - (Read-LifeOSMetric $document '播放起始私有提交')) -gt 0.01 -or
        [math]::Abs($privateMiB[30] - (Read-LifeOSMetric $document '播放末次私有提交')) -gt 0.01 -or
        [math]::Abs(($privateMiB | Sort-Object)[29] - (Read-LifeOSMetric $document '播放逐秒私有提交 P95')) -gt 0.01) {
        throw 'Memory summary does not match the time series'
    }
}
Push-Location -LiteralPath $root
try {
    $env:CARGO_TARGET_DIR = Join-Path $root 'target'
    python qa/test-gate.py --release --features acceptance --bin lifeos resident::acceptance::measurement_fixture -- --exact --ignored --nocapture
    if ($LASTEXITCODE -or -not (Test-Path -LiteralPath $history -PathType Leaf)) {throw 'Encrypted fixture generation failed'}
    # Run the two-minute OS counter check alongside the isolated playback tests.
    $backgroundCheck = Start-Process -FilePath python -ArgumentList 'qa/check-background.py' -NoNewWindow -PassThru
    $hash = (Get-FileHash -LiteralPath $history -Algorithm SHA256).Hash
    $options = [System.Diagnostics.ProcessStartInfo]::new()
    $options.FileName = $binary
    $options.WorkingDirectory = $fixture
    $options.UseShellExecute = $false
    $options.Environment['LOCALAPPDATA'] = $fixture
    function Invoke-LifeOSTest([string]$argument, [int]$timeoutMs = 206000, [int]$expectedCode = 0) {
        $options.ArgumentList.Clear()
        $options.ArgumentList.Add($argument)
        $process = [System.Diagnostics.Process]::Start($options)
        try {
            if (!$process.WaitForExit($timeoutMs)) {
                $process.Kill($true)
                [void]$process.WaitForExit(10000)
                throw "Timed out $argument"
            }
            if ($process.ExitCode -ne $expectedCode) {throw "$argument exited with code $($process.ExitCode)"}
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
    # Reuse only the isolated 31-minute profile. A page contains at most
    # 512 observations per screen, so both continuous tracks cross a cut.
    if ($options.Environment['LOCALAPPDATA'] -cne $fixture -or
        (Test-Path -LiteralPath (Join-Path $fixture 'LifeOS/Rewind/location.db'))) {
        throw 'Activity checks require the isolated synthetic archive without a location override'
    }
    $activityPath = Join-Path (Split-Path -LiteralPath $binary) 'LifeOS-100-rc2-Activity.html'
    if (Test-Path -LiteralPath $activityPath) {throw 'Unexpected stale activity report'}
    $inventory = @(Get-ChildItem -LiteralPath $fixture -Force -Recurse | Select-Object -ExpandProperty FullName)
    Invoke-LifeOSTest '--activity-check' 30000
    $watchPath = Join-Path (Split-Path -LiteralPath $binary) 'LifeOS-100-rc2-Watch.html'
    if (Test-Path -LiteralPath $watchPath) {throw 'Unexpected old watch report'}
    Invoke-LifeOSTest '--watch-check' 30000 5
    $watch = [IO.File]::ReadAllText($watchPath, [Text.UTF8Encoding]::new($false,$true))
    if (!$watch.Contains('LifeOS 1.0.0-rc.2') -or !$watch.Contains('问题判断数</td><th>0</th>') -or
        $watch -match 'SecretFixture|history\.db|\d{13}|[a-z]:[\\/]|data:|https?://|<(img|video|canvas|script|iframe)\b' -or
        $watch.Contains($fixture) -or $watch.Contains($root)) {throw 'Unsafe watch aggregate'}
    Move-Item -LiteralPath $watchPath -Destination (Join-Path $root 'target/ci-watch.html')
    $after = @(Get-ChildItem -LiteralPath $fixture -Force -Recurse | Select-Object -ExpandProperty FullName)
    if (Compare-Object -ReferenceObject $inventory -DifferenceObject $after) {
        throw 'Activity check changed the synthetic profile file list'
    }
    if ((Get-FileHash -LiteralPath $history -Algorithm SHA256).Hash -ne $hash -or
        ((Test-Path -LiteralPath "$history-wal") -and (Get-Item -LiteralPath "$history-wal").Length)) {
        throw 'Activity check modified the archive or wrote to its WAL'
    }
    $activity = [IO.File]::ReadAllText($activityPath, [Text.UTF8Encoding]::new($false,$true))
    if (!$activity.Contains('LifeOS 1.0.0-rc.2') -or !$activity.Contains('扫描完成') -or
        $activity -match 'SecretFixture|history\.db|\d{13}|[a-z]:[\\/]|data:|https?://|<(img|video|canvas|script|iframe)\b' -or
        $activity.Contains($fixture) -or $activity.Contains($root)) {
        throw 'Incomplete or unsafe activity report'
    }
    $counts = @{
        '至少一屏有记录'=1860; '双屏同时有记录'=1860; '主屏覆盖'=1860; '副屏覆盖'=1860
        '主屏片段'=2; '副屏片段'=2; '已读页数'=2; '扫描记录数'=1860
        '画面片段内的采样'=1860; '带文字索引的采样'=2
        '相邻索引变化'=0; '相邻索引重复'=0; '相邻索引不可比较'=1856
    }
    foreach ($entry in $counts.GetEnumerator()) {
        if ((Read-LifeOSMetric $activity $entry.Key) -ne $entry.Value) {throw "Invalid activity metric $($entry.Key)"}
    }
    $median = Read-LifeOSMetric $activity '单页耗时 P50'
    $tail = Read-LifeOSMetric $activity '单页耗时 P95'
    $total = Read-LifeOSMetric $activity '快照查询总耗时'
    if ($median -le 0 -or $tail -lt $median -or ($total + 0.002) -lt ($median + $tail)) {
        throw 'Inconsistent page or snapshot timing'
    }
    Move-Item -LiteralPath $activityPath -Destination (Join-Path $root 'target/ci-activity.html') -Force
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
    Assert-LifeOSPlayback $html
    Move-Item -LiteralPath $output -Destination $destination -Force
    Invoke-LifeOSTest '--stress'
    $stress = Join-Path $fixture 'LifeOS-100-rc2-stress.html'
    $report = [IO.File]::ReadAllText($stress, [Text.UTF8Encoding]::new($false,$true))
    foreach ($expected in @('已完成双屏实测','最长双屏重叠 1860.0 s','就绪 · 100 个样本','时间轴就绪 · 100 个样本','双屏拖动 · 40 个样本','隔离压力测试','DPAPI 解密均值','双屏拖动私有提交峰值','持续回放私有提交峰值','解码回退重试','顺序续解','相对逐帧重解少送')) {
        if (!$report.Contains($expected)) {throw "Missing stress evidence for $expected"}
    }
    Assert-LifeOSPlayback $report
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
