#requires -Version 5.1
# Exercises report parsing and comparisons without starting a client or capturing a desktop.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'Compare.ps1')

function Assert-Compare([bool]$Condition, [string]$Name) {
    if (!$Condition) { throw "Comparison self-test failed ($Name)" }
}
function Assert-CompareRejected([scriptblock]$Block, [string]$Name) {
    try { $null = & $Block } catch { return }
    throw "Comparison should have rejected $Name"
}
function New-CoverageFixture($Build, [int]$Rounds) {
    $total = $Rounds * 2
    $sent = $total+4
    $rows = ''
    foreach ($lane in 0,1) {
        for ($j = 0; $j -lt $Rounds; $j++) {
            $id = 12375493 + (((2L*$j+$lane)*7925609) % 86500000)
            $rows += "<tr><td>$($lane+1)<td>$id<td>30.01 s<td>48.5<td>命中"
        }
    }
    return @"
<html><p>LifeOS $($Build.Version) · $($Build.Commit) · DDA · HEVC · 双屏同时切换 $Rounds 轮，每轮 8 秒</p>
<h2>画面正确 $total / $total　·　可检索 $total / $total</h2>
<p>主屏 $Rounds / $Rounds 与 $Rounds / $Rounds　·　副屏 $Rounds / $Rounds 与 $Rounds / $Rounds。</p>
<p>提交 $sent 帧，入库 $sent 帧，复用 102 次。采样提交 P95 4.62 ms，最大晚到 2.69 ms。</p>
<p>测试进程 CPU 平均 0.23%，秒采样峰值 3.81%。</p><table>$rows</table></html>
"@
}

$base = [pscustomobject]@{ Version='0.9.8'; Commit='25604a89' }
$next = [pscustomobject]@{ Version='1.0.0-rc.2'; Commit='c0ffee00' }
$left = New-CoverageFixture $base 12
$right = New-CoverageFixture $next 12
$a = Read-Coverage $left $base 12
$b = Read-Coverage $right $next 12
$a | Add-Member -NotePropertyName Link -NotePropertyValue 'a.html'
$b | Add-Member -NotePropertyName Link -NotePropertyValue 'b.html'
Assert-Compare (($a.Hits -eq 24) -and ($a.Metric['主屏 · 平均 PSNR (dB)'] -eq 48.5)) 'quick'
Assert-Compare ((Get-TrialVerdict $a $b).Title -eq '快测仅作观察') 'quick verdict'
$lower = Read-Coverage ($right.Replace('48.5<td>','48.4<td>')) $next 12
Assert-Compare ((Get-TrialVerdict $a $lower).Losses.Count -eq 24) 'per-event quality'
$miss = $right.Replace('可检索 24 / 24','可检索 23 / 24').Replace('主屏 12 / 12 与 12 / 12','主屏 12 / 12 与 11 / 12').Replace('12375493<td>30.01 s<td>48.5<td>命中','12375493<td>30.01 s<td>48.5<td>未建索引')
$c = Read-Coverage $miss $next 12
Assert-Compare ((Get-TrialVerdict $a $c).Losses.Count -eq 1 -and $c.Hits -eq 23) 'missed retrieval'
$other = Read-Coverage ($right.Replace('HEVC','H.264')) $next 12
Assert-Compare (!(Get-TrialVerdict $a $other).Comparable) 'incompatible encoders'
$unknown = Read-Coverage ($right.Replace('0.23%','缺测')) $next 12
Assert-Compare ((Get-TrialVerdict $a $unknown).Notes.Count -gt 0) 'missing measurement'
Assert-CompareRejected {Read-Coverage $left $next 12} 'wrong version'
Assert-CompareRejected {Read-Coverage $right $next 50} 'wrong rounds'
Assert-CompareRejected {Read-Coverage ($right.Replace('12375493','12375494')) $next 12} 'wrong code'
Assert-CompareRejected {Read-Coverage ($right.Replace('入库 28','入库 27')) $next 12} 'frame loss'
Assert-CompareRejected {Read-Coverage ($right.Replace('28 帧','12 帧')) $next 12} 'impossible frame count'
Assert-CompareRejected {Read-Coverage ($right.Replace('命中','未入库')) $next 12} 'quality without image'
Assert-CompareRejected {Read-Coverage ($right.Replace('画面正确 24','画面正确 23')) $next 12} 'misleading summary'
Assert-CompareRejected {Read-Coverage ($right.Replace('30.01 s','31.01 s')) $next 12} 'late queries'
$full = Read-Coverage (New-CoverageFixture $next 50) $next 50
Assert-Compare ((Get-TrialVerdict $full $full).Notes.Count -eq 0 -and $full.Rows.Count -eq 100) 'full'
Assert-CompareRejected {Get-TrialVerdict $full $a} 'mixed modes'
$section = New-TrialSection $a $b
$page = New-ComparisonPage $section $base.Commit $next.Commit $true
Assert-Compare ($page.Contains('1.0.0-rc.2 → 0.9.8') -and $page.Contains('48.5') -and $page.Contains('快测仅作观察')) 'page'
$testRoot = Join-Path ([IO.Path]::GetTempPath()) ('lifeos-compare-'+[guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($testRoot)
try {
    $manifest = ''
    foreach ($filename in 'COMMIT','LifeOS-QA.exe','LifeOS.exe') {
        $target = Join-Path $testRoot $filename
        [IO.File]::WriteAllText($target,'25604a899e06e196488df2642064a986f74a4565')
        $manifest += (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash + '  '+$filename+[Environment]::NewLine
    }
    [IO.File]::WriteAllText((Join-Path $testRoot 'SHA256SUMS.txt'),$manifest)
    Assert-Compare ((Get-Build $testRoot '0.9.8').Commit -eq '25604a89') 'checksum'
    [IO.File]::AppendAllText((Join-Path $testRoot 'LifeOS-QA.exe'),'mismatch')
    Assert-CompareRejected {Get-Build $testRoot '0.9.8'} 'checksum mismatch'
    # A valid directory from another kit has its own internally consistent manifest.
    # Comparing only the short ID displayed in the report would miss this mix-up.
    $savedPin = $script:packagedCandidateCommit
    try {
        $actualCommit = 'c0ffee00' + ('a' * 32)
        $manifest = ''
        foreach ($filename in 'COMMIT','LifeOS-QA.exe','LifeOS.exe') {
            $target = Join-Path $testRoot $filename
            [IO.File]::WriteAllText($target,$actualCommit)
            $manifest += (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash + '  '+$filename+[Environment]::NewLine
        }
        [IO.File]::WriteAllText((Join-Path $testRoot 'SHA256SUMS.txt'),$manifest)
        $script:packagedCandidateCommit = $actualCommit
        Assert-Compare ((Get-Build $testRoot '1.0.0-rc.2').Commit -eq 'c0ffee00') 'correct packaged build'
        $script:packagedCandidateCommit = 'c0ffee00' + ('b' * 32)
        Assert-CompareRejected {Get-Build $testRoot '1.0.0-rc.2'} 'whole candidate folder from a different kit'
    } finally {
        $script:packagedCandidateCommit = $savedPin
    }
    $fixture = Join-Path $testRoot 'sample.html'
    $started = [datetime]::UtcNow
    [IO.File]::WriteAllText($fixture,$left)
    Assert-Compare ((Read-FreshReport $fixture $started) -eq $left) 'fresh report'
    [IO.File]::SetLastWriteTimeUtc($fixture,$started.AddMinutes(-5))
    Assert-CompareRejected {Read-FreshReport $fixture $started} 'stale report'
} finally {
    Remove-Item -LiteralPath $testRoot -Recurse -Force
}
$stressFile = Join-Path $PSScriptRoot '../target/ci-stress.html'
if (Test-Path -LiteralPath $stressFile -PathType Leaf) {
    $raw = [IO.File]::ReadAllText($stressFile)
    $bench = Read-Stress $raw $next
    Assert-Compare ($bench.Metric['呼出成功次数 (次)'] -eq 100) 'stress'
    Assert-CompareRejected {Read-Stress ($raw.Replace('回放循环 0 次','回放循环 1 次')) $next} 'wrong fixture'
    Assert-CompareRejected {Read-Stress ($raw.Replace('CPU 回退','省略')) $next} 'omitted stress field'
    Assert-CompareRejected {Read-Stress ($raw.Replace(' 项通过','9 项通过')) $next} 'false stress summary'
    Write-Host 'Verified the native synthetic playback report.'
}
Write-Host 'LifeOS comparison self-test OK. No display capture or desktop history access.'
