#requires -Version 5.1
[CmdletBinding()]
param(
    [ValidateSet('Menu','Quick','Full','Stress','All')][string]$Mode = 'Menu',
    [switch]$Reverse,
    [switch]$NoOpen
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$invariant = [Globalization.CultureInfo]::InvariantCulture
# The kit builder fills this in. The unpackaged CI job checks its own GITHUB_SHA.
$script:packagedCandidateCommit = ''

function Get-OneMatch([string]$Source, [string]$Pattern, [string]$Name) {
    $found = [regex]::Matches($Source, $Pattern)
    if ($found.Count -ne 1) { throw "报告缺项或格式不符　$Name" }
    return $found[0]
}

function Convert-Metric([string]$Value) {
    if ($Value -eq '缺测') { return $null }
    if ($Value -notmatch '^[0-9]{1,12}(\.[0-9]{1,6})?$') { throw '无效的数值' }
    return [double]::Parse($Value, $invariant)
}

function Get-Build([string]$Root, [string]$Version) {
    $commit = [IO.File]::ReadAllText((Join-Path $Root 'COMMIT')).Trim()
    if (($commit -cnotmatch '^[a-f0-9]{40}$') -or
        (($Version -eq '0.9.8') -and ($commit -ne '25604a899e06e196488df2642064a986f74a4565'))) {
        throw "版本标记无效　$Version"
    }
    if ($Version -eq '1.0.0-rc.2' -and $script:packagedCandidateCommit -and
        $commit -cne $script:packagedCandidateCommit) {
        throw '候选版本与本次对比包不一致。请将整份 ZIP 重新解压到新目录，再运行 START.cmd。'
    }
    $list = [IO.File]::ReadAllText((Join-Path $Root 'SHA256SUMS.txt'))
    $hashes = @{}
    foreach ($name in 'COMMIT','LifeOS-QA.exe','LifeOS.exe') {
        $item = Get-OneMatch $list ('(?im)^([0-9a-f]{64}) +\*?' + [regex]::Escape($name) + '\r?$') $name
        $hashes[$name] = $item.Groups[1].Value
        $actual = (Get-FileHash -LiteralPath (Join-Path $Root $name) -Algorithm SHA256).Hash
        if ($actual -ne $hashes[$name]) { throw "文件校验失败　$Version / $name" }
    }
    return [pscustomobject]@{ Version=$Version; Hashes=$hashes; Root=$Root; Commit=$commit.Substring(0,8) }
}

function Read-FreshReport([string]$Path, [datetime]$Started) {
    $file = Get-Item -LiteralPath $Path
    if ($file.LastWriteTimeUtc -lt $Started.AddSeconds(-2) -or $file.Length -lt 20 -or $file.Length -gt 4194304) {
        throw '报告时间或大小异常，已停止比较'
    }
    $html = [IO.File]::ReadAllText($file.FullName, [Text.UTF8Encoding]::new($false,$true))
    if (!$html.TrimEnd().EndsWith('</html>')) { throw '报告不完整' }
    return $html
}

function Read-Coverage([string]$Html, $Build, [int]$Rounds) {
    $total = 2 * $Rounds
    $id = [regex]::Escape("LifeOS $($Build.Version) · $($Build.Commit) · DDA · ")
    $header = Get-OneMatch $Html ($id + "(HEVC|H\.264) · 双屏同时切换 $Rounds 轮，每轮 8 秒") '版本与编码'
    $score = Get-OneMatch $Html "画面正确 (\d+) / $total\s*·\s*可检索 (\d+) / $total</h2>" '画面与检索'
    $sides = Get-OneMatch $Html "主屏 (\d+) / $Rounds 与 (\d+) / $Rounds\s*·\s*副屏 (\d+) / $Rounds 与 (\d+) / $Rounds。" '分屏'
    $counts = Get-OneMatch $Html '提交 (\d+) 帧，入库 (\d+) 帧，复用 (\d+) 次。' '提交与入库'
    $duration = Get-OneMatch $Html '采样提交 P95 ([\d.]+ ms|缺测)，最大晚到 ([\d.]+ ms|缺测)。' '提交延迟'
    $cpu = Get-OneMatch $Html '测试进程 CPU 平均 ([\d.]+%|缺测)，秒采样峰值 ([\d.]+%|缺测)。' '处理器'
    $sent = [int]$counts.Groups[1].Value
    $reuse = [int]$counts.Groups[3].Value
    if ($sent -le 0 -or $sent -ne [int]$counts.Groups[2].Value -or (($sent+$reuse) % 2) -ne 0) {
        throw '帧数不一致，无法比较'
    }
    $rows = [regex]::Matches($Html, '<tr><td>([12])<td>(\d+)<td>([\d.]+) s<td>([\d.]+)<td>([^<]+)')
    if ($rows.Count -ne $total) { throw '双屏数字事件明细缺失' }
    $visible = @(0,0)
    $hits = @(0,0)
    $samples = @{}
    $quality = @(@(),@())
    foreach ($r in $rows) {
        $lane = [int]$r.Groups[1].Value - 1
        $code = $r.Groups[2].Value
        $delay = Convert-Metric $r.Groups[3].Value
        $psnr = Convert-Metric $r.Groups[4].Value
        $status = $r.Groups[5].Value
        $found = $status -eq '命中'
        $noImage = $status -in @('未入库','解码失败','画面不符或不清晰')
        if ($samples.ContainsKey($code) -or $delay -lt 30 -or $delay -gt 31 -or ($noImage -ne ($psnr -eq 0)) -or
            $status -notin @('命中','未入库','解码失败','画面不符或不清晰','未建索引','文字不符','检索遗漏','前五未定位对应帧')) {
            throw '数字明细重复或无效'
        }
        if ($found) { $hits[$lane]++ }
        if ($psnr -gt 0) { $visible[$lane]++; $quality[$lane] += $psnr }
        $samples[$code] = [pscustomobject]@{ Screen=$lane; Found=$found; Db=$psnr; Reason=$status }
    }
    for ($i=0; $i -lt $total; $i++) {
        $key = [string](12375493 + (([long]$i * 7925609) % 86500000))
        if (!$samples.ContainsKey($key) -or $samples[$key].Screen -ne ($i % 2)) { throw '数字序列或对应屏幕有误' }
    }
    $frames = $visible[0]+$visible[1]
    $search = $hits[0]+$hits[1]
    if ($frames -gt $sent -or $frames -ne [int]$score.Groups[1].Value -or $search -ne [int]$score.Groups[2].Value) {
        throw '汇总与逐帧数据不符'
    }
    $m = [ordered]@{}
    $m["画面正确 / $total 次"] = $frames
    $m["前五条可找回 / $total 次"] = $search
    $m['前五条找回率 (%)'] = [math]::Round(100*$search/$total, 2)
    for ($i=0; $i -lt 2; $i++) {
        if ($visible[$i] -ne [int]$sides.Groups[(2*$i+1)].Value -or $hits[$i] -ne [int]$sides.Groups[(2*$i+2)].Value) {
            throw '分屏数据不符'
        }
        $label = @('主屏','副屏')[$i]
        $m["$label · 画面 / $Rounds 次"] = $visible[$i]
        $m["$label · 找回 / $Rounds 次"] = $hits[$i]
        $m["$label · 最低 PSNR (dB)"] = $null
        $m["$label · 平均 PSNR (dB)"] = $null
        if ($quality[$i].Count -gt 0) {
            $q = $quality[$i] | Measure-Object -Minimum -Average
            $m["$label · 最低 PSNR (dB)"] = $q.Minimum
            $m["$label · 平均 PSNR (dB)"] = [math]::Round($q.Average, 3)
        }
    }
    $m['采样提交 P95 (ms)'] = Convert-Metric ($duration.Groups[1].Value -replace ' ms$','')
    $m['最大晚到 (ms)'] = Convert-Metric ($duration.Groups[2].Value -replace ' ms$','')
    $m['测试 CPU 平均 (%)'] = Convert-Metric ($cpu.Groups[1].Value -replace '%$','')
    $m['秒采样 CPU 峰值 (%)'] = Convert-Metric ($cpu.Groups[2].Value -replace '%$','')
    $m['已提交且入库 (帧)'] = $sent
    $m['静态复用 (次)'] = $reuse
    return [pscustomobject]@{ Kind='capture'; Metric=$m; Codec=$header.Groups[1].Value; Rows=$samples; Frames=$frames; Hits=$search; Total=$total }
}

function Read-Stress([string]$Html, $Build) {
    if (!$Html.Contains("LifeOS $($Build.Version) · 双屏回放") -or !$Html.Contains('合成 1080p AVC 双轨，每屏 930 帧') -or !$Html.Contains('回放循环 0 次')) {
        throw '压力报告来源或素材不匹配'
    }
    $g = Get-OneMatch $Html '(\d+) 项通过\s*(\d+) 项未通过\s*(\d+) 项待验证' '回放结论'
    $tags = @("class='ok'>通过","class='bad'>未通过","class='na'>待验证")
    for ($i=0; $i -lt 3; $i++) {
        if ([regex]::Matches($Html,$tags[$i]).Count -ne [int]$g.Groups[$i+1].Value) {
            throw '回放总分与逐项判定不一致'
        }
    }
    $canvas = Get-OneMatch $Html '画布 (\d+) × (\d+)' '回放画布'
    $m = [ordered]@{}
    $fields = [ordered]@{
        '呼出成功次数'='次'; '首次视觉反馈 · 最慢'='ms'; '进程内首次打开 · 首帧'='ms'; '连续重开 · P95'='ms'
        '工作集峰值'='MiB'; '私有提交 · 抽样峰值'='MiB'; '双屏拖动 P95'='ms'; '双屏拖动吞吐'='步/s'
        '随机双屏定位 P95'='ms'; '60× 双屏同步换画'='组/s'; '同步换画间隔 P95'='ms'; '60× 回放 CPU'='%'
        '持续播放时长'='s'; '双屏同步换画次数'='组'; 'UI 提交频率'='Hz'; 'UI 提交间隔 P95'='ms'
        'UI 最长提交间隔'='ms'; 'D3D11 设备'='WARP'; '纹理直通率'='%'; 'CPU 回退'='次'
    }
    foreach ($name in $fields.Keys) {
        $unit = $fields[$name]
        $pattern = '<td>'+[regex]::Escape($name)+'</td><td>([\d.]+|缺测) '+[regex]::Escape($unit)+'</td>'
        $capture = Get-OneMatch $Html $pattern $name
        $m["$name ($unit)"] = Convert-Metric $capture.Groups[1].Value
    }
    $duration = $m['持续播放时长 (s)']
    if ($m['呼出成功次数 (次)'] -ne 100 -or $duration -lt 30 -or $m['双屏同步换画次数 (组)'] -le 0 -or
        [math]::Abs($m['双屏同步换画次数 (组)']/$duration-$m['60× 双屏同步换画 (组/s)']) -gt 0.02) {
        throw '压力回放不完整，或组数与速度不符'
    }
    $source = "AVC · $($canvas.Groups[1].Value) × $($canvas.Groups[2].Value) · WARP $($m['D3D11 设备 (WARP)'])"
    return [pscustomobject]@{ Kind='stress'; Metric=$m; Codec=$source; Failed=[int]$g.Groups[2].Value; Missing=[int]$g.Groups[3].Value }
}

function Get-ScreenKey {
    Add-Type -AssemblyName System.Windows.Forms
    $screens = @([System.Windows.Forms.Screen]::AllScreens)
    if ($screens.Count -ne 2) { throw '需要两块运行在扩展模式的显示器' }
    $items = foreach ($screen in $screens) {
        $screen.DeviceName + '/' + $screen.Bounds.ToString() + '/' + $screen.Primary + '/' + $screen.BitsPerPixel
    }
    return ($items -join '|')
}

function Invoke-OneTrial($Build, [string]$Trial, [string]$Folder, [string]$ScreenKey) {
    if (Get-Process -Name 'LifeOS','LifeOS-QA' -ErrorAction SilentlyContinue) {
        throw '请从托盘退出 LifeOS 和其他测试程序后再试。工具不会关闭正在使用的程序。'
    }
    $isStress = $Trial -eq 'Stress'
    $timeout = 360
    switch ($Trial) {
        'Quick'  { $arg = '--quick-coverage'; $suffix = 'quick'; $rounds = 12 }
        'Full'   { $arg = '--coverage'; $suffix = 'coverage'; $rounds = 50; $timeout = 750 }
        'Stress' { $arg = '--stress'; $suffix = 'stress'; $rounds = 0 }
        default  { throw '无效的测试类型' }
    }
    if (!$isStress -and ((Get-ScreenKey) -ne $ScreenKey)) { throw '测试前显示器状态改变，请重新测试' }
    $name = $Trial+'-'+$Build.Version
    $dir = Join-Path $Folder $name
    if ([IO.Directory]::Exists($dir)) { throw '拒绝复用测试目录' }
    [void][IO.Directory]::CreateDirectory($dir)
    $report = 'LifeOS-'+$Build.Version.Replace('.','')+'-'+$suffix+'.html'
    $path = Join-Path $dir $report
    $exe = Join-Path $dir 'LifeOS-QA.exe'
    $prod = Join-Path $dir 'LifeOS.exe'
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $exe
    $info.WorkingDirectory = $dir
    $info.UseShellExecute = $false
    $info.Arguments = $arg
    # Never enable experimental Q70 in either child. Leave the user's environment intact.
    $info.EnvironmentVariables.Remove('LIFEOS_ADAPTIVE_HEVC')
    $child = $null
    $peakWS = 0L
    $peakPrivate = 0L
    try {
        foreach ($file in 'LifeOS-QA.exe','LifeOS.exe') {
            $dest = Join-Path $dir $file
            [IO.File]::Copy((Join-Path $Build.Root $file),$dest,$false)
            if ((Get-FileHash -LiteralPath $dest -Algorithm SHA256).Hash -ne $Build.Hashes[$file]) { throw '副本摘要不符' }
        }
        if (Test-Path -LiteralPath $path) { throw '发现旧报告，拒绝比较' }
        Write-Host "正在测试 $name　$($Build.Commit)　按 Esc 取消" -ForegroundColor Cyan
        $started = [datetime]::UtcNow
        $clock = [Diagnostics.Stopwatch]::StartNew()
        $child = [Diagnostics.Process]::Start($info)
        while (!$child.WaitForExit(500)) {
            if ($clock.Elapsed.TotalSeconds -gt $timeout) {
                $child.Kill()
                [void]$child.WaitForExit(5000)
                throw '测试超时，仅停止本次测试进程'
            }
            try {
                $child.Refresh()
                $peakWS = [math]::Max($peakWS, $child.PeakWorkingSet64)
                $peakPrivate = [math]::Max($peakPrivate, $child.PrivateMemorySize64)
            } catch {
                if (!$child.HasExited) { throw }
            }
        }
        $code = $child.ExitCode
        if ($code -ne 0) {
            $note = switch ($code) {
                4 {'LifeOS 正在运行，请先通过托盘退出'}
                5 {'显示器数量不符，或无法建立临时测试库'}
                6 {'测试已取消'}
                7 {'显示输出异常'}
                8 {'采集被中断，请保持测试卡在前台'}
                9 {'报告写入失败'}
                10 {'隐私保护生效，请先关闭排除应用'}
                default {'未能完成测试'}
            }
            throw "$name · $note · 退出码 $code"
        }
        if (!$isStress -and ((Get-ScreenKey) -ne $ScreenKey)) { throw '显示器配置发生变化，拒绝比较' }
        $html = Read-FreshReport $path $started
        if ($isStress) { $data = Read-Stress $html $Build }
        else { $data = Read-Coverage $html $Build $rounds }
        $data.Metric['测试进程工作集峰值 (MiB)'] = if ($peakWS -gt 0) { [math]::Round($peakWS / 1MB,2) } else { $null }
        $data.Metric['测试进程私有内存抽样峰值 (MiB)'] = if ($peakPrivate -gt 0) { [math]::Round($peakPrivate / 1MB,2) } else { $null }
        $data | Add-Member -NotePropertyName Link -NotePropertyValue ($name+'/'+$report)
        return $data
    } finally {
        if ($null -ne $child) { $child.Dispose() }
        foreach ($item in $exe,$prod) {
            if ([IO.File]::Exists($item)) { Remove-Item -LiteralPath $item -Force -ErrorAction SilentlyContinue }
        }
    }
}

function Get-TrialVerdict($A, $B) {
    $notes = @()
    $losses = @()
    $validPair = $A.Kind -eq $B.Kind -and $A.Codec -eq $B.Codec
    if (!$validPair) { $notes += '编码、画布或设备路径不同，不能直接比较' }
    foreach ($key in $A.Metric.Keys) {
        if ($null -eq $A.Metric[$key] -or $null -eq $B.Metric[$key]) { $notes += '存在缺测项'; break }
    }
    if ($A.Kind -eq 'capture') {
        if ($A.Total -ne $B.Total) { throw '组数不同，无法比较' }
        foreach ($key in $A.Rows.Keys) {
            $x = $A.Rows[$key]
            $y = $B.Rows[$key]
            if (($x.Found -and !$y.Found) -or $y.Db -lt $x.Db) {
                $losses += ('屏 {0} · {1}　{2} → {3}　{4} → {5} dB' -f ($x.Screen+1), $key,$x.Reason,$y.Reason,$x.Db,$y.Db)
            }
        }
        if ($losses.Count) { $notes += "$($losses.Count) 个样本的检索命中或画质下降" }
        if ($A.Frames -lt $A.Total -or $B.Frames -lt $B.Total) { $notes += '存在无画面或 PSNR 无效的样本' }
        if ($B.Total -eq 100 -and ($B.Frames -lt 99 -or $B.Hits -lt 95)) { $notes += '新版未达到 99 张正确画面和 95 次检索命中的目标' }
        if ($B.Total -lt 100 -and $B.Hits -lt $B.Total) { $notes += '快测存在未命中事件' }
    } else {
        if ($A.Missing -or $B.Missing) { $notes += '原始回放报告中存在待验证项' }
        if ($B.Failed) { $notes += "新版回放有 $($B.Failed) 项未达目标" }
    }
    $status = if (!$validPair) { '不可比' } elseif ($notes.Count) { '需要复核' } elseif ($B.Kind -eq 'stress') { '新版回放目标已满足' } elseif ($B.Total -lt 100) { '快测仅作观察' } else { '数字样本未见画质或检索退步' }
    return [pscustomobject]@{ Title=$status; Notes=$notes; Losses=$losses; Comparable=$validPair }
}

function Format-Result($Number) {
    if ($null -eq $Number) { return '缺测' }
    return ([double]$Number).ToString('0.###',$invariant)
}
function Convert-Text([string]$Value) { return [Net.WebUtility]::HtmlEncode($Value) }
function New-TrialSection($A, $B) {
    $check = Get-TrialVerdict $A $B
    $tint = if ($check.Notes.Count) { 'attention' } else { 'observation' }
    if ($B.Kind -eq 'capture') {
        $heading = "双屏采集与检索 · $($B.Total) 个数字事件"
        $scope = '每屏每轮显示 8 秒，约 30 秒后检查前五条能否回到正确画面。PSNR 取已匹配数字区域的绿通道，每张比较首个合格画面。任何单个样本检索丢失或 PSNR 下滑均列出供复核。高对比数字不能代表中文、小字或全部 OCR 表现。'
    } else {
        $heading = '双轨回放 · 100 次呼出'
        $scope = '合成双路 1080p AVC 片段。换画统计要求两屏时间戳均有变化。WARP 为 1 表示使用软件图形设备，不能代表物理显卡。'
    }
    $output = '<section><h2>'+ $heading +'</h2><div class="'+$tint+'"><strong>'+$check.Title+'</strong>'
    if ($check.Notes.Count) { $output += '　' + ($check.Notes -join '。') + '。' }
    $output += '</div><p>'+ $scope +'</p><p class="reports"><span><a href="'+$A.Link+'">0.9.8 原始报告</a>　'+(Convert-Text $A.Codec)+'</span><span><a href="'+$B.Link+'">1.0.0-rc.2 原始报告</a>　'+(Convert-Text $B.Codec)+'</span></p>'
    if ($check.Losses.Count) {
        $output += '<details><summary>查看逐项差异</summary><pre>' + (Convert-Text (($check.Losses | Sort-Object) -join [Environment]::NewLine)) + '</pre></details>'
    }
    $output += '<div class="scroll"><table><thead><tr><th>指标</th><th>0.9.8</th><th>1.0.0-rc.2</th><th>新版 − 旧版</th></tr></thead><tbody>'
    foreach ($k in $A.Metric.Keys) {
        $x = $A.Metric[$k]; $y = $B.Metric[$k]
        $diff = '—'; $tone = ''
        if ($check.Comparable -and $null -ne $x -and $null -ne $y) {
            $delta = [math]::Round(([double]$y - [double]$x),3)
            $diff = Format-Result $delta
            if ($delta -gt 0) { $diff = '+'+$diff }
            if ($delta -ne 0 -and $k -notmatch '复用|已提交|持续播放时长|D3D11 设备|双屏同步换画次数') {
                $higher = $k -match 'PSNR|找回|画面|吞吐|提交频率|换画 |直通率|呼出成功'
                $tone = if (($delta -gt 0) -eq $higher) { 'gain' } else { 'loss' }
            }
        }
        $output += '<tr><td>'+(Convert-Text $k)+'</td><td>'+(Format-Result $x)+'</td><td>'+(Format-Result $y)+'</td><td class="'+$tone+'">'+$diff+'</td></tr>'
    }
    return $output+'</tbody></table></div></section>'
}

function New-ComparisonPage([string]$Sections, [string]$Before, [string]$After, [bool]$Reversed) {
    $order = if ($Reversed) { '1.0.0-rc.2 → 0.9.8' } else { '0.9.8 → 1.0.0-rc.2' }
    $stamp = Get-Date -Format 'yyyy-MM-dd HH:mm'
    return @"
<!doctype html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>LifeOS 双屏对比 · $stamp</title>
<style>
*{box-sizing:border-box}body{background:#f4f6fb;color:#172843;margin:0;font:15px/1.7 "Segoe UI","Microsoft YaHei",sans-serif}
main{max-width:920px;margin:42px auto;padding:0 16px}header,section{background:white;border:1px solid #dee5f0;border-radius:17px;margin-bottom:18px;padding:23px 28px}
h1{font-size:28px;line-height:1.35;margin:8px 0}h2{font-size:21px;margin:0 0 12px}
small,p,footer{color:#526783}p{margin:10px 0}a,summary{color:#255bc9;cursor:pointer}
.scroll,pre{overflow:auto}pre{font-size:14px}table{font-variant-numeric:tabular-nums;border-collapse:collapse;width:100%;min-width:500px}
td,th{text-align:right;border-bottom:1px solid #e4eaf3;padding:10px 9px}td:first-child,th:first-child{text-align:left}
th{background:#edf3fc;color:#324664}td:nth-child(3){font-weight:600}.gain{color:#00745c}.loss{color:#b7352f}
.attention,.observation{padding:12px 14px;border-radius:10px}.attention{background:#fff4dd;color:#89510b}.observation{background:#eef4ff;color:#2754af}
.reports{display:flex;gap:4px 22px;flex-wrap:wrap}
@media(max-width:620px){
 main{margin:12px auto;padding:0 8px}header,section{padding:14px 12px}h1{font-size:24px}h2{font-size:19px}
 table{font-size:13px;min-width:0}td,th{padding:8px 3px;white-space:nowrap}
 td:first-child,th:first-child{white-space:normal;line-height:1.45;overflow-wrap:anywhere}
 .reports{font-size:14px;column-gap:16px}
}
</style></head><body><main><header><small>LifeOS　 /　 Windows x64　 /　 $stamp</small><h1>双屏性能对比</h1>
<div>0.9.8 · $Before　 /　 1.0.0-rc.2 · $After</div><p>每项依次运行 $order。差值为新版减旧版，百分比指标的差值为百分点。绿色表示改善，红色表示下降。单轮数据受温度和缓存影响，建议交换顺序再测一次。</p>
<small>工作集和私有内存取自测试进程，每 500 ms 读取一次。测试卡、诊断和临时库均会占用资源，不能代替后台办公或长期稳定性验收。未写入个人历史。</small></header>
$Sections
<footer>数据仅保存在本机。无须联网即可查看本页。保留同目录下的分项报告，可逐项核对。</footer></main></body></html>
"@
}

function Start-LifeOSComparison {
    $choice = $Mode
    Write-Host 'LifeOS 0.9.8 与 1.0.0-rc.2 双屏对比' -ForegroundColor Cyan
    Write-Host '请从托盘退出 LifeOS。请勿在远程桌面中测试。'
    Write-Host '采集测试会在两块扩展屏幕上全屏显示数字，仅读取排除设置，采用临时内存库。'
    Write-Host '先关闭敏感窗口与通知，保持屏幕常亮，不要切换窗口或分辨率。按 Esc 取消。'
    Write-Host '不启动正式版，不修改个人历史。结果只保存在解压目录内。'
    if ($choice -eq 'Menu') {
        Write-Host '  1   快测  24 个数字，每版约 2 分钟'
        Write-Host '  2   完整 100 个数字，每版约 7 分钟'
        Write-Host '  3   回放压力  纯合成素材，每版 100 次呼出，无须实际录屏'
        Write-Host '  4   完整采集和回放压力'
        Write-Host '1、2、4 会实录两屏，两版合计约 4–5、15、20–30 分钟，结束后自动打开本机报告。'
        Write-Host '两版实录开始前各需点一次“确定”，直接回车会取消。请留在电脑前。' -ForegroundColor Yellow
        do {
            $key = Read-Host '输入 1 至 4 开始，直接回车取消'
            if ([string]::IsNullOrWhiteSpace($key)) { return }
            $key=$key.Trim()
            if ($key -notmatch '^[1234]$') { Write-Host '请输入 1、2、3 或 4。' -ForegroundColor Yellow }
        } until ($key -match '^[1234]$')
        $choice = switch ($key) {
            '1' { 'Quick' }
            '2' { 'Full' }
            '3' { 'Stress' }
            '4' { 'All' }
            default { 'Cancel' }
        }
        if ($choice -eq 'Cancel') { return }
    }
    $plan = if ($choice -eq 'All') { 'Full','Stress' } else { $choice }
    $a = Get-Build (Join-Path $PSScriptRoot 'baseline') '0.9.8'
    $b = Get-Build (Join-Path $PSScriptRoot 'candidate') '1.0.0-rc.2'
    if ($a.Commit -eq $b.Commit -or $a.Hashes['LifeOS-QA.exe'] -eq $b.Hashes['LifeOS-QA.exe']) {
        throw '两个版本相同，拒绝比较'
    }
    $screens = if ($choice -ne 'Stress') { Get-ScreenKey } else { '' }
    $folder = Join-Path $PSScriptRoot ('Runs\'+(Get-Date -Format 'yyyyMMdd-HHmmss')+'-'+[guid]::NewGuid().ToString('N').Substring(0,6))
    [void][IO.Directory]::CreateDirectory($folder)
    Write-Host "结果目录　$folder"
    $sections = ''
    $order = if ($Reverse) { $b,$a } else { $a,$b }
    foreach ($trial in $plan) {
        $results = @{}
        foreach ($build in $order) {
            $results[$build.Version] = Invoke-OneTrial $build $trial $folder $screens
            Start-Sleep -Milliseconds 1200
        }
        $sections += New-TrialSection $results['0.9.8'] $results['1.0.0-rc.2']
    }
    $report = Join-Path $folder 'LifeOS-Compare.html'
    $page = New-ComparisonPage $sections $a.Commit $b.Commit ([bool]$Reverse)
    [IO.File]::WriteAllText($report,$page,[Text.UTF8Encoding]::new($false))
    Write-Host "测试结束，请查看　$report" -ForegroundColor Cyan
    if (!$NoOpen) {
        try { Invoke-Item -LiteralPath $report } catch { Write-Warning '请在结果目录中手动打开报告' }
    }
}
if ($MyInvocation.InvocationName -ne '.') {
    try { Start-LifeOSComparison } catch {
        Write-Host ('测试未完成　'+$_.Exception.Message) -ForegroundColor Yellow
        exit 1
    }
}
