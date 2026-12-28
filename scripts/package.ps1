# Run from a clean checkout after cargo build --release --locked on Windows x64.
# Requires PowerShell 7. No installation, certificate creation or desktop capture.
[CmdletBinding()]
param(
    [string] $Exe,
    [switch] $SkipMsix
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'Package on Windows with PowerShell 7.' }
$root = Split-Path $PSScriptRoot -Parent
$dist = Join-Path $root 'dist'
if (Test-Path -LiteralPath $dist) {
    $dest = Get-Item -LiteralPath $dist -Force
    if (!$dest.PSIsContainer -or $dest.LinkType -or @(Get-ChildItem -Force -LiteralPath $dist).Count) {
        throw 'Use a clean, empty dist directory. Existing artifacts are never overwritten.'
    }
}
if (!$Exe) {
    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
    $Exe = Join-Path $target 'release/lifeos.exe'
}
$binary = Get-Item -LiteralPath $Exe
# Cargo's release path may be an NTFS hard link to its hashed output.
# Reject reparse points (symlinks/junctions), not normal hard-linked PE files.
Write-Host "Build output size $($binary.Length) link type '$($binary.LinkType)'"
if ($binary.PSIsContainer -or ($binary.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $binary.Length -eq 0) { throw 'Invalid build output.' }
$readme = Get-Item -LiteralPath (Join-Path $root 'README.md')
if ($readme.LinkType -or $readme.PSIsContainer) { throw 'Expected an ordinary README.md.' }
$manifestText = Get-Content -LiteralPath (Join-Path $root 'Cargo.toml') -Raw
if ($manifestText -notmatch '(?m)^version\s*=\s*"(\d+\.\d+\.\d+)"') { throw 'Expected package version x.y.z.' }
$version = $Matches[1]
$name = "LifeOS-$version-Windows-x64"
$revision = if ($env:GITHUB_SHA) { $env:GITHUB_SHA } else { git -C $root rev-parse --verify HEAD }
if ($revision -notmatch '^[a-fA-F0-9]{40,64}$') { throw 'Missing git revision.' }

function Get-Digest([string] $File) {
    (Get-FileHash -LiteralPath $File -Algorithm SHA256).Hash.ToLowerInvariant()
}
function Write-Checksums([string] $Directory) {
    $list = Get-ChildItem -File -LiteralPath $Directory | Sort-Object Name | ForEach-Object {
        "$(Get-Digest $_.FullName)  $($_.Name)"
    }
    Set-Content -LiteralPath (Join-Path $Directory 'SHA256SUMS') -Value $list -Encoding ascii
}
function Test-X64([string] $File) {
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($File))
    try {
        if ($reader.ReadUInt16() -ne 0x5A4D) { throw 'Missing DOS header.' }
        $reader.BaseStream.Position = 60
        $reader.BaseStream.Position = $reader.ReadUInt32()
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) {
            throw 'The executable must be an x64 Windows PE.'
        }
    } finally { $reader.Dispose() }
}
function New-TestMsix([string] $Stage, [string] $Application, [string] $Output) {
    $sdk = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits/10/bin'
    $tool = Get-ChildItem -Path "$sdk/10.*/x64/makeappx.exe" -File -ErrorAction SilentlyContinue |
        Sort-Object { [version]$_.Directory.Parent.Name } -Descending | Select-Object -First 1
    if (!$tool) { throw 'MakeAppx not installed.' }
    $assets = Join-Path $Stage 'Assets'
    New-Item -Path $assets -ItemType Directory -Force | Out-Null
    Copy-Item -LiteralPath $Application -Destination (Join-Path $Stage 'LifeOS.exe')
    Add-Type -AssemblyName System.Drawing
    foreach ($n in 44,50,150) {
        $graphic = [Drawing.Bitmap]::new($n,$n)
        $canvas = [Drawing.Graphics]::FromImage($graphic)
        $pen = [Drawing.Pen]::new([Drawing.Color]::FromArgb(101,213,255),[single]($n / 12))
        try {
            $canvas.SmoothingMode = [Drawing.Drawing2D.SmoothingMode]::AntiAlias
            $canvas.Clear([Drawing.Color]::FromArgb(21,29,46))
            $canvas.DrawArc($pen,[single]($n*.18),[single]($n*.18),[single]($n*.64),[single]($n*.64),[single]-120,[single]300)
            $canvas.DrawLine($pen,[single]($n*.5),[single]($n*.30),[single]($n*.5),[single]($n*.53))
            $canvas.DrawLine($pen,[single]($n*.5),[single]($n*.50),[single]($n*.65),[single]($n*.61))
            $graphic.Save((Join-Path $assets "Logo$n.png"), [Drawing.Imaging.ImageFormat]::Png)
        } finally { $pen.Dispose(); $canvas.Dispose(); $graphic.Dispose() }
    }
    # Microsoft test-only unsigned package OID. Never sign or install in CI.
    $appx = @"
<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
 xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10"
 xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"
 IgnorableNamespaces="uap rescap">
 <Identity Name="LifeOS.Desktop.Test" Publisher="CN=LifeOS, OID.2.25.311729368913984317654407730594956997722=1" Version="$version.0" ProcessorArchitecture="x64" />
 <Properties>
  <DisplayName>LifeOS</DisplayName>
  <PublisherDisplayName>LifeOS</PublisherDisplayName>
  <Logo>Assets\Logo50.png</Logo>
 </Properties>
 <Dependencies><TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.22000.0" MaxVersionTested="10.0.26100.0" /></Dependencies>
 <Resources><Resource Language="zh-CN" /><Resource Language="en-US" /></Resources>
 <Applications>
  <Application Id="LifeOS" Executable="LifeOS.exe" EntryPoint="Windows.FullTrustApplication">
   <uap:VisualElements DisplayName="LifeOS" Description="Local visual history" BackgroundColor="#151D2E"
      Square44x44Logo="Assets\Logo44.png" Square150x150Logo="Assets\Logo150.png" />
  </Application>
 </Applications>
 <Capabilities><rescap:Capability Name="runFullTrust" /></Capabilities>
</Package>
"@
    Set-Content -Value $appx -LiteralPath (Join-Path $Stage 'AppxManifest.xml') -Encoding utf8NoBOM
    $packArgs = @('pack', '/d', ('"' + $Stage + '"'), '/p', ('"' + $Output + '"'), '/o')
    $pack = Start-Process -FilePath $tool.FullName -ArgumentList $packArgs -NoNewWindow -Wait -PassThru
    if ($pack.ExitCode -ne 0 -or !(Test-Path -LiteralPath $Output -PathType Leaf)) { throw 'MakeAppx pack failed.' }
    $package = [IO.Compression.ZipFile]::OpenRead($Output)
    try {
        if (!$package.GetEntry('AppxManifest.xml') -or !$package.GetEntry('LifeOS.exe') -or $package.GetEntry('AppxSignature.p7x')) {
            throw 'Invalid unsigned test package contents.'
        }
    } finally { $package.Dispose() }
}

Test-X64 $binary.FullName
$work = Join-Path ([IO.Path]::GetTempPath()) ("lifeos-package-" + [guid]::NewGuid().ToString('N'))
New-Item -Path $work -ItemType Directory | Out-Null
try {
    $portable = Join-Path $work 'portable'
    $outputDir = Join-Path $work 'artifacts'
    New-Item -Path $portable,$outputDir -ItemType Directory | Out-Null
    $app = Join-Path $portable 'LifeOS.exe'
    $report = Join-Path $outputDir 'SelfTest.txt'
    Copy-Item -LiteralPath $binary.FullName -Destination $app
    $proc = Start-Process -FilePath $app -WorkingDirectory $work -ArgumentList @('--self-test', ('"' + $report + '"')) -PassThru
    if (!$proc.WaitForExit(90000)) { $proc.Kill(); $proc.WaitForExit(); throw 'Self-test timed out' }
    if (Test-Path -LiteralPath $report -PathType Leaf) { Write-Host (Get-Content -Raw -LiteralPath $report) }
    if ($proc.ExitCode -ne 0 -or !(Test-Path -LiteralPath $report -PathType Leaf)) {
        throw "Self-test failed or did not write a report. Exit code $($proc.ExitCode)."
    }
    $results = Get-Content -LiteralPath $report -Raw -Encoding utf8
    if (!$results -or $results -notmatch '(?m)^SELF-TEST PASS\s*$' -or $results -match '(?im)^\s*(error|fail(?:ed|ure)?)\b') {
        throw 'Missing synthetic smoke-test success marker or report indicates an error.'
    }
    Copy-Item -LiteralPath $readme.FullName -Destination (Join-Path $portable 'README.md')
    $manual = @'
# LifeOS 交互验收

建议在 Windows 11 x64 的独立测试账户操作。仅选择没有个人信息的测试窗口。不要上传本地历史、真实屏幕画面或 OCR 文本。

1. 解压便携包，核验 SHA256SUMS，运行 LifeOS.exe。确认初次启用前没有记录。使用托盘或 Ctrl+Alt+Space 唤起界面。
2. 打开空白记事本，输入 LIFEOS-TEST-2026 和一段中文。明确选中此窗口并开始记录。等待至少两个采集周期，换行并编辑文本。
3. 切换到另一个不含个人信息的应用，再回到记事本。时间轴应只出现所选窗口的有效画面。按 Ctrl+Alt+P 暂停，改变内容，验证暂停期间无新增记录。
4. 回看历史，核对颜色、文字、时间、缩放和方向。测试中文输入及搜索。若系统 OCR 不可用，记录状态并检查语言包与应用包标识，不要误判为截图失败。
5. 收藏一帧，从托盘退出后重新打开，检查收藏与历史。删除该帧，再次退出并重启，确认记录和检索结果均已消失。
6. 使用锁屏、窗口最小化、关闭目标窗口、混合 DPI 多屏和睡眠唤醒检查边界。遇到可疑采集立即暂停，保留不含私人内容的复现步骤。
7. 通过任务管理器记录空闲与工作时的 CPU、专用 GPU 引擎、内存和磁盘增量。SelfTest.txt 只测合成图和存储，不代表实际桌面性能。

## 关于未签名 MSIX

便携包可独立运行。仅在 Windows SDK 工具可用且打包成功时另附未签名 MSIX，供 Windows 11 测试机验证系统 OCR 的应用包标识。它不包含证书，未自动安装。带可执行文件的未签名包需管理员权限，可能影响所有用户。仅在受控测试环境完成来源和散列核验后，依照微软的测试包说明操作。

https://learn.microsoft.com/windows/msix/package/unsigned-package
'@
    Set-Content -LiteralPath (Join-Path $portable 'Manual-Testing.md') -Value $manual -Encoding utf8NoBOM
    $versionInfo = @("LifeOS $version", "Git $revision", 'Target Windows x64', "LifeOS.exe SHA256 $(Get-Digest $app)", "Executable bytes $($binary.Length)")
    Set-Content -LiteralPath (Join-Path $portable 'Version.txt') -Value $versionInfo -Encoding ascii
    # Allowlist the only files that may leave the working directory.
    $expected = @('LifeOS.exe','README.md','Manual-Testing.md','Version.txt')
    if (Compare-Object $expected @(Get-ChildItem -Force -LiteralPath $portable -Name)) { throw 'Unexpected staging contents.' }
    Write-Checksums $portable
    $zip = Join-Path $outputDir "$name-Portable.zip"
    [IO.Compression.ZipFile]::CreateFromDirectory($portable,$zip,[IO.Compression.CompressionLevel]::Optimal,$false)
    $zipBytes = (Get-Item -LiteralPath $zip).Length
    $archive = [IO.Compression.ZipFile]::OpenRead($zip)
    try {
        if (Compare-Object ($expected + 'SHA256SUMS') @($archive.Entries.FullName)) { throw 'Portable archive failed inspection.' }
        $stream = $archive.GetEntry('LifeOS.exe').Open()
        try {
            $digest = (Get-FileHash -InputStream $stream -Algorithm SHA256).Hash.ToLowerInvariant()
            if ($digest -ne (Get-Digest $binary.FullName)) { throw 'Archived executable hash does not match.' }
        } finally { $stream.Dispose() }
    } finally { $archive.Dispose() }

    $sizeStatus = if ($binary.Length -gt 65MB -or $zipBytes -gt 25MB) { 'OVER TARGET' } else { 'PASS' }
    if ($sizeStatus -ne 'PASS') { Write-Warning 'Portable package exceeds a size target. Review Build.txt.' }
    $msixStatus = 'Not requested'
    if (!$SkipMsix) {
        $testPackage = Join-Path $work "$name-Unsigned-Test.msix"
        try {
            New-TestMsix (Join-Path $work 'msix') $app $testPackage
            Move-Item -LiteralPath $testPackage -Destination $outputDir
            $msixStatus = 'Unsigned test build, not installed'
        } catch {
            $msixStatus = 'Skipped, inspect SDK packaging log'
            Write-Warning "Optional MSIX skipped. $($_.Exception.Message)"
        }
    }
    $build = $versionInfo + @("Portable zip bytes $zipBytes","Targets 65 MiB exe, 25 MiB zip. $sizeStatus","MSIX $msixStatus")
    $build | Write-Host
    Set-Content -LiteralPath (Join-Path $outputDir 'Build.txt') -Value $build -Encoding ascii
    Copy-Item -LiteralPath (Join-Path $portable 'Manual-Testing.md') -Destination $outputDir
    Write-Checksums $outputDir
    New-Item -Path $dist -ItemType Directory -Force | Out-Null
    Get-ChildItem -LiteralPath $outputDir -File | ForEach-Object {
        Move-Item -LiteralPath $_.FullName -Destination $dist
    }
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction Stop
}
