#requires -Version 5.1
[CmdletBinding()]
param(
    [switch]$SelfTest,
    [ValidateSet("Menu","Base","Default","Clues","Compare")][string]$Arm = "Menu",
    [ValidateSet("Idle","Scroll","Switch","Video","Paused","Ask")][string]$Scene = "Idle",
    [ValidateSet("DDA","WGC")][string]$Backend = "DDA",
    [ValidateRange(120,1800)][int]$Seconds = 600,
    [ValidateRange(1,99)][int]$Round = 1
)
Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
$baseDigest = "a7d2ab9e080a9d926423e9b4fa4f918dc51865bc3182abeb71b1adbc9549adc9"
$logical = [Environment]::ProcessorCount
$output = Join-Path $PSScriptRoot "continuity-runs"

# The sampled program is already running. No settings, history, input, window
# contents, instance names, host names or command lines are read or exported.
if (-not ("LifeOsCounters" -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class LifeOsCounters {
    [StructLayout(LayoutKind.Sequential)]
    public struct Io {
        public ulong Reads, Writes, Other, ReadBytes, WriteBytes, OtherBytes;
    }
    [DllImport("kernel32.dll", SetLastError=true)]
    private static extern bool GetProcessIoCounters(IntPtr h, out Io counters);
    public static Io Snapshot(IntPtr h) {
        Io io;
        if (!GetProcessIoCounters(h,out io)) throw new System.ComponentModel.Win32Exception();
        return io;
    }
}
'@
}

function Get-GpuSnapshot([int]$TargetId) {
    # WMI uses stable class names on localized systems. A missing instance
    # is unknown, including on WARP or when the GPU driver is unavailable.
    try {
        $rows = @(Get-CimInstance -ClassName Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine -Filter "Name LIKE 'pid_$($TargetId)_%'" -OperationTimeoutSec 2 -ErrorAction Stop |
            Where-Object { $_.Name.StartsWith("pid_$($TargetId)_") })
        $sample = [ordered]@{}
        foreach ($kind in "VideoEncode","VideoDecode","Copy","3D","Compute") {
            $metrics = @($rows | Where-Object {
                $_.Name -match ("_engtype_" + $kind + "(?:_|$)") -and $null -ne $_.UtilizationPercentage
            } | ForEach-Object { [double]$_.UtilizationPercentage })
            $sample[$kind] = if ($metrics.Count) { ($metrics | Measure-Object -Maximum).Maximum } else { $null }
        }
        return $sample
    } catch { return $null }
}

function Get-CounterSample($Target, $Watch) {
    $Target.Refresh()
    if ($Target.HasExited) { throw "目标进程已退出，本轮无效。" }
    $io = [LifeOsCounters]::Snapshot($Target.Handle)
    return [pscustomobject]@{
        time = $Watch.Elapsed.TotalSeconds
        cpu = $Target.TotalProcessorTime.TotalSeconds
        ws = $Target.WorkingSet64 / 1MB
        private = $Target.PrivateMemorySize64 / 1MB
        read = [long]$io.ReadBytes
        write = [long]$io.WriteBytes
        writes = [long]$io.Writes
    }
}

function Get-P95([double[]]$Values) {
    if (!$Values.Count) { throw "缺少样本" }
    $ordered = @($Values | Sort-Object)
    return $ordered[[int][math]::Ceiling($ordered.Count * .95) - 1]
}

function Get-Stats($Samples) {
    $n = $Samples.Count - 1
    if ($n -lt 60) { throw "样本不足 60 秒" }
    $begin = $Samples[0]
    $last = $Samples[$n]
    $duration = $last.time - $begin.time
    $peakMinute = 0.0
    $cpu = [Collections.Generic.List[double]]::new()
    $wsTotal = 0.0
    $peakPrivate = 0.0
    for ($i = 1; $i -le $n; $i++) {
        $a = $Samples[$i - 1]
        $b = $Samples[$i]
        $dt = $b.time - $a.time
        if ($dt -lt .5 -or $dt -gt 1.5 -or $b.cpu -lt $a.cpu -or
            $b.write -lt $a.write -or $b.read -lt $a.read -or $b.writes -lt $a.writes) {
            throw "采样中断或计数器回退，本轮无效。"
        }
        $cpu.Add(($b.cpu - $a.cpu) * 100 / ($logical * $dt))
        $wsTotal += $b.ws * $dt
        $peakPrivate = [math]::Max($peakPrivate, $b.private)
        if ($i -ge 60) {
            $p = $Samples[$i - 60]
            $value = ($b.cpu - $p.cpu) * 100 / ($logical * ($b.time - $p.time))
            $peakMinute = [math]::Max($peakMinute, $value)
        }
    }
    $avg = ($last.cpu - $begin.cpu) * 100 / ($logical * $duration)
    $p95 = Get-P95 $cpu.ToArray()
    $wsMean = $wsTotal / $duration
    return [ordered]@{
        seconds = $duration
        cpu_mean_pct = $avg
        cpu_p95_pct = $p95
        cpu_worst60_pct = $peakMinute
        working_set_mean_mib = $wsMean
        private_peak_mib = $peakPrivate
        read_bytes = ($last.read - $begin.read)
        write_bytes = ($last.write - $begin.write)
        write_ops = ($last.writes - $begin.writes)
        within_background_limits = ($avg -le 2 -and $p95 -le 2 -and $peakMinute -le 2 -and $wsMean -le 120)
    }
}

function Measure-Resident($Target, [int]$Count, [switch]$TestProbe) {
    $log = [Collections.Generic.List[object]]::new()
    $gpu = [Collections.Generic.List[object]]::new()
    $probe = Get-GpuSnapshot $Target.Id
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $log.Add((Get-CounterSample $Target $watch))
    $anchor = $watch.Elapsed.TotalMilliseconds
    for ($i = 1; $i -le $Count; $i++) {
        $wait = [math]::Ceiling($anchor + $i * 1000 - $watch.Elapsed.TotalMilliseconds)
        if ($wait -gt 0) { [Threading.Thread]::Sleep([int]$wait) }
        $log.Add((Get-CounterSample $Target $watch))
        if ($null -ne $probe -and ($i % 10 -eq 0 -or $i -eq $Count)) {
            $v = Get-GpuSnapshot $Target.Id
            if ($null -ne $v) { $gpu.Add([ordered]@{second=$i; engine_max_pct=$v}) }
        }
    }
    if ($TestProbe) { return $log.Count }
    $stat = Get-Stats $log
    if ($stat.seconds -lt ($Count - .10)) { throw "采样不足" }
    $available = @($gpu | Where-Object { $null -ne $_.engine_max_pct.VideoEncode }).Count
    return [ordered]@{
        counters = $stat
        gpu_video_encode_samples = $available
        gpu = $gpu.ToArray()
        samples = $log.ToArray()
    }
}

function Assert-Counters {
    # 120 known intervals, 6 spikes. P95 must still be 1%, and a single
    # 60-second window must be judged separately from the whole trace.
    $known = [Collections.Generic.List[object]]::new()
    $cpuTime = 0.0
    for ($k = 0; $k -le 120; $k++) {
        if ($k -gt 0) {
            if ($k -le 6) { $cpuTime += .18 * $logical } else { $cpuTime += .01 * $logical }
        }
        $known.Add([pscustomobject]@{
            time=[double]$k; cpu=$cpuTime; ws=120.0; private=126.0
            read=2L*$k; write=100L*$k; writes=1L*$k
        })
    }
    $s = Get-Stats $known
    if ($s.within_background_limits -or [math]::Abs($s.cpu_p95_pct - 1) -gt .00001 -or
        [math]::Abs($s.cpu_mean_pct - 1.85) -gt .00001 -or [math]::Abs($s.cpu_worst60_pct - 2.7) -gt .00001 -or
        $s.write_bytes -ne 12000 -or $s.read_bytes -ne 240 -or $s.working_set_mean_mib -ne 120) {
        throw "Synthetic counter arithmetic failed"
    }
    $known[49].time = 51.0
    $rejected = $false
    try { $null = Get-Stats $known } catch { $rejected = $true }
    if (!$rejected) { throw "Accepted an interrupted sample" }
    $child = Start-Process -FilePath "$PSHOME\powershell.exe" -WindowStyle Hidden -PassThru -ArgumentList "-NoProfile -NonInteractive -Command Start-Sleep -Seconds 45"
    try {
        $count = Measure-Resident $child 3 -TestProbe
        if ($count -ne 4) { throw "Missing Windows process counter samples" }
    } finally {
        if (!$child.HasExited) { $child.Kill() }
        $child.Dispose()
    }
    Write-Host "PASS counter math, gap rejection and Windows process probe. No hardware verdict."
}

function Get-CandidateDigest {
    $exe = Join-Path $PSScriptRoot "LifeOS.exe"
    $hash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
    $checksum = Get-Content -LiteralPath (Join-Path $PSScriptRoot "SHA256SUMS.txt")
    if ($hash -eq $baseDigest -or @($checksum | Where-Object { $_ -eq "$hash  LifeOS.exe" }).Count -ne 1) {
        throw "候选程序和验收包校验信息不匹配。"
    }
    return $hash
}

function Get-OutputPath([string]$Which) {
    return (Join-Path $output "$Backend-$Scene-$Seconds-$Round-$Which.json")
}

function Compare-Round([string]$CandidateDigest) {
    $previous = $null
    $results = foreach ($a in "Base", "Default", "Clues") {
        $item = Get-Content -LiteralPath (Get-OutputPath $a) -Raw | ConvertFrom-Json
        $expected = if ($a -eq "Base") { $baseDigest } else { $CandidateDigest }
        if ($item.sha256 -ne $expected -or $item.arm -ne $a -or $item.backend -ne $Backend -or
            $item.scene -ne $Scene -or $item.round -ne $Round -or $item.logical_cpu -ne $logical -or
            $item.trace.samples.Count -ne ($Seconds + 1) -or $item.candidate_sha256 -ne $CandidateDigest) {
            throw "版本、负载、轮次或处理器不一致，无法比较。"
        }
        $s = Get-Stats $item.trace.samples
        if ([math]::Abs($s.seconds - $Seconds) -gt 1) { throw "样本时长不符" }
        if ($null -eq $previous) { $previous = $s }
        $status = if ($Scene -in "Ask","Paused") { "观察" } elseif ($s.within_background_limits) { "符合" } else { "超出" }
        [pscustomobject]@{
            arm = $a
            CPU = [math]::Round($s.cpu_mean_pct,4)
            dCPU = [math]::Round(($s.cpu_mean_pct - $previous.cpu_mean_pct),4)
            P95 = [math]::Round($s.cpu_p95_pct,4)
            max60s = [math]::Round($s.cpu_worst60_pct,4)
            WS = [math]::Round($s.working_set_mean_mib,2)
            dWS = [math]::Round(($s.working_set_mean_mib - $previous.working_set_mean_mib),2)
            writeMiB = [math]::Round(($s.write_bytes / 1MB),2)
            encSamples = $item.trace.gpu_video_encode_samples
            cpuWS = $status
        }
    }
    $results | Format-Table -AutoSize | Out-Host
    Write-Host "dCPU 为相对基线的百分点，内存单位 MiB。仅 cpuWS 栏按后台 CPU 和工作集门槛核对。"
    Write-Host "encSamples 为编码引擎可用读数个数。零个读数表示缺测。请另核对 GPU 和前台响应。"
}

if ($SelfTest) { Assert-Counters; exit 0 }
if ($Arm -eq "Menu") {
    Write-Host "LifeOS 1.3 双屏运行开销对照"
    Write-Host "使用专门的 Windows 测试账户和合成内容。先阅读 continuity.md 并手工启动对应版本。"
    Write-Host "本工具只读取进程计数器。它不会启动、配置、停止 LifeOS 或读取历史。"
    $Arm = Read-Host "Base 基线 1.2 / Default 新版关闭线索 / Clues 新版启用线索 / Compare 同轮比较"
    $Scene = Read-Host "Idle 静置 / Scroll 滚动 / Switch 切换 / Video 视频 / Paused 暂停 / Ask 查询"
    $Backend = Read-Host "DDA 或 WGC"
    $Seconds = [int](Read-Host "每轮秒数，建议 600，允许 120 至 1800")
    $Round = [int](Read-Host "轮次 1 至 99，每次换轮请使用新编号")
}
if ($Arm -notin "Base","Default","Clues","Compare") { throw "请指定测试组。" }
$candidate = Get-CandidateDigest
if ($Arm -eq "Compare") { Compare-Round $candidate; exit 0 }
$path = Get-OutputPath $Arm
if (Test-Path -LiteralPath $path) { throw "本轮已有记录，请更换轮次。" }
$targets = @(Get-Process -Name LifeOS -ErrorAction SilentlyContinue |
    Where-Object { $_.SessionId -eq [Diagnostics.Process]::GetCurrentProcess().SessionId })
if ($targets.Count -ne 1) { throw "测试会话中必须恰好有一个 LifeOS 进程，请先断开外部助手。" }
$target = $targets[0]
$digest = (Get-FileHash -LiteralPath $target.MainModule.FileName -Algorithm SHA256).Hash.ToLowerInvariant()
$expected = if ($Arm -eq "Base") { $baseDigest } else { $candidate }
if ($digest -ne $expected) { throw "运行的程序与所选构建不一致。" }
Write-Host "核对开关和录制状态。10 秒后开始，持续 $Seconds 秒。不要切换测试组。"
Start-Sleep -Seconds 10
$trace = Measure-Resident $target $Seconds
$record = [ordered]@{
    arm=$Arm; backend=$Backend; scene=$Scene; round=$Round; logical_cpu=$logical
    sha256=$digest; candidate_sha256=$candidate; declared_by_operator=$true; trace=$trace
}
$null = [IO.Directory]::CreateDirectory($output)
$json = $record | ConvertTo-Json -Depth 8
$writer = [IO.StreamWriter]::new([IO.File]::Open($path, "CreateNew", "Write", "None"), [Text.UTF8Encoding]::new($false))
try { $writer.WriteLine($json) } finally { $writer.Dispose() }
$trace.counters | Format-Table -AutoSize | Out-Host
Write-Host "已保存本轮进程指标到 continuity-runs。GPU 编码有效样本数为 $($trace.gpu_video_encode_samples)。"
