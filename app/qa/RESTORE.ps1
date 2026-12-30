#requires -Version 5.1
param([switch]$SelfTest)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
function Get-BackupArgument([string]$Path) {
    $clean = $Path.TrimEnd('\')
    if (!$clean -or $clean.Contains('"')) { throw '备份路径无效' }
    return '--recover-archive "' + $clean + '"'
}
if ($SelfTest) {
    if ((Get-BackupArgument 'D:\中文 A\备份\') -cne '--recover-archive "D:\中文 A\备份"') { throw '路径校验失败' }
    $launcher = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'RESTORE.cmd') -Raw
    if (!$launcher.Contains('".\LifeOS.exe" --recover-archive')) { throw '恢复命令无效' }
    exit 0
}
$picker = New-Object System.Windows.Forms.FolderBrowserDialog
$picker.Description = '请先从托盘退出 LifeOS，再选择含 LifeOS.snapshot 的备份文件夹。'
$picker.ShowNewFolderButton = $false
try {
    if ($picker.ShowDialog() -ne 'OK') { exit 0 }
    $folder = $picker.SelectedPath
} finally { $picker.Dispose() }
if (!(Test-Path -LiteralPath (Join-Path $folder 'LifeOS.snapshot') -PathType Leaf)) { throw '所选文件夹中没有 LifeOS.snapshot。' }
$exe = Join-Path $PSScriptRoot 'LifeOS-QA.exe'
$proc = Start-Process -FilePath $exe -ArgumentList (Get-BackupArgument $folder) -PassThru -Wait
switch ($proc.ExitCode) {
    0 { exit 0 }
    6 { exit 0 }
    4 { throw '请先从托盘完全退出 LifeOS。' }
    3 { throw '请在原 Windows 账户下运行，确认本机已有 LifeOS 数据目录。' }
    default { throw '未能恢复，请检查磁盘空间、Windows 账户和备份完整性。' }
}
