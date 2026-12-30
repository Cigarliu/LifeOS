# Read only. No changes to startup, no application launch and no output files.
$ErrorActionPreference = 'Stop'
function Read-LifeOSLoginValue([string]$Subkey) {
    $k = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($Subkey)
    if ($null -eq $k) { return }
    try {
        $value = $k.GetValue('LifeOS.Rewind', $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        return ,$value
    } finally { $k.Close() }
}
function Show-LifeOSLoginStatus {
    $root = 'Software\Microsoft\Windows\CurrentVersion'
    $entry = Read-LifeOSLoginValue "$root\Run"
    $approval = Read-LifeOSLoginValue "$root\Explorer\StartupApproved\Run"
    $list = @(Get-Process -Name LifeOS -ErrorAction SilentlyContinue)
    Write-Host 'LifeOS   /   登录启动检查'
    Write-Host '请在登录 Windows 后、手动打开 LifeOS 前检查。本工具不修改设置，不上传结果。'
    if ($list.Count) {
        Write-Host "进程   正在运行，共 $($list.Count) 个。请检查隐藏的托盘图标或按回溯快捷键。"
    } else { Write-Host '进程   当前未发现 LifeOS.exe。系统可能延后启动，稍后可再次检查。' }
    if ($null -eq $entry) {
        Write-Host '启动项   未注册。请手动打开所需版本，在设置里打开“登录 Windows 时启动”。'
        return
    }
    if ($entry -isnot [string] -or $entry -notmatch '^"([A-Za-z]:\\[^"]+\.exe)"$') {
        Write-Host '启动项   无法识别。请在要使用的版本中检查启动项。'
        return
    }
    $exe = $Matches[1]
    if ([IO.File]::Exists($exe)) {
        Write-Host '启动项   指向的本地程序存在。'
        $local = Join-Path $PSScriptRoot 'LifeOS.exe'
        if ([IO.File]::Exists($local) -and $exe -ne $local) {
            Write-Host '路径   指向另一份程序。若需要本目录版本，请在其设置中点“改用当前程序”。'
        }
        if ($list.Count -and ($list | Where-Object { $_.Path -eq $exe })) {
            Write-Host '进程路径   与启动项一致。'
        }
    } else {
        Write-Host '路径   文件不存在或目前不可访问。请将程序放在固定的本机目录，再检查自启设置。'
    }
    if ($null -eq $approval) {
        Write-Host '系统开关   未检测到单独的禁用标记。'
    } elseif ($approval -is [byte[]] -and $approval.Count -eq 12 -and [BitConverter]::ToUInt32($approval,0) -in 3,7) {
        Write-Host '系统开关   已禁用。请在 Windows 设置 → 应用 → 启动里检查 LifeOS。'
    } elseif ($approval -is [byte[]] -and $approval.Count -eq 12 -and [BitConverter]::ToUInt32($approval,0) -in 2,6) {
        Write-Host '系统开关   检测到启用标记。'
    } else { Write-Host '系统开关   请在 Windows 设置 → 应用 → 启动中核对。' }
    Write-Host '以上是当前状态，无法证明某次登录时进程是否曾启动后退出。'
}
Show-LifeOSLoginStatus
