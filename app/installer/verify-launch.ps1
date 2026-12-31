# Interactive smoke test for one disposable Windows Actions job. Leave the
# wizard defaults alone and never click anything in the LifeOS window.
#requires -Version 7.0
param([Parameter(Mandatory)][string]$Directory)
$ErrorActionPreference = 'Stop'
$local = [Environment]::GetFolderPath('LocalApplicationData')
$target = Join-Path $local 'Programs\LifeOS\LifeOS.exe'
function Get-RawUserPath {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment')
    if (!$key) { return }
    try {
        $raw = $key.GetValue('Path', $null, 'DoNotExpandEnvironmentNames')
        if ($null -ne $raw) { return "$($key.GetValueKind('Path'))|$raw" }
    } finally { $key.Dispose() }
}
if (!$IsWindows -or $env:GITHUB_ACTIONS -ne 'true' -or
    (Test-Path "$local\LifeOS") -or (Test-Path "$local\Programs\LifeOS") -or
    (Test-Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\LifeOS.Rewind_is1') -or
    (Get-Process -Name LifeOS -ErrorAction SilentlyContinue)) {
    throw 'Use a clean Windows Actions runner.'
}
$setup = @(Get-ChildItem -LiteralPath $Directory -File -Filter 'LifeOS-*-Setup-x64.exe')
if ($setup.Count -ne 1 -or (Get-Content "$Directory/COMMIT" -Raw).Trim() -ne $env:GITHUB_SHA -or
    (Get-FileHash $setup[0].FullName).Hash -ne ((Get-Content "$Directory/SHA256SUMS") -split ' ')[0]) {
    throw 'Unexpected installer artifact.'
}
$originalPath = Get-RawUserPath
Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class SetupWizard {
    delegate bool EnumProc(IntPtr h, IntPtr data);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr FindWindow(string cls,string title);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr h,EnumProc cb,IntPtr data);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr h);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h,StringBuilder val,int size);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr SendMessage(IntPtr h,int msg,IntPtr size,StringBuilder text);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h,int msg,IntPtr w,IntPtr l);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h,out uint id);
    public static bool Click(string label) {
        var wizard = FindWindow("TWizardForm",null);
        var title = new StringBuilder(512);
        if(wizard==IntPtr.Zero || GetWindowText(wizard,title,512)==0 || !title.ToString().Contains("LifeOS")) return false;
        bool sent = false;
        EnumChildWindows(wizard,(h,data)=>{
            if(!IsWindowVisible(h)||!IsWindowEnabled(h)) return true;
            var sb = new StringBuilder(128);
            SendMessage(h,0x000D,(IntPtr)128,sb);
            if(sb.ToString().Replace("&","").Trim().TrimEnd('>').Trim()!=label) return true;
            sent=PostMessage(h,0x00F5,IntPtr.Zero,IntPtr.Zero);
            return !sent;
        },IntPtr.Zero);
        return sent;
    }
    public static bool Opened(uint process) {
        var window = FindWindow("LifeOS.Rewind.4","LifeOS");
        uint id;
        return IsWindowVisible(window) && GetWindowThreadProcessId(window,out id)!=0 && id==process;
    }
}
'@
$wizard = Start-Process -FilePath $setup[0].FullName -ArgumentList '/SP-','/LANG=en','/NORESTART' -PassThru
foreach ($label in 'Next','Install','Finish') {
    $timeout = [DateTime]::UtcNow.AddSeconds(50)
    while (![SetupWizard]::Click($label)) {
        if ($wizard.HasExited -or [DateTime]::UtcNow -gt $timeout) { throw "Missing setup action $label" }
        Start-Sleep -Milliseconds 200
    }
    Write-Host "Clicked $label using the default choices"
}
if (!$wizard.WaitForExit(30000) -or $wizard.ExitCode -ne 0) { throw 'Installer failed' }
if ($originalPath -cne (Get-RawUserPath)) { throw 'Default setup modified the user PATH.' }
for ($i=0; $i -lt 150; $i++) {
    $app = @(Get-Process -Name LifeOS -ErrorAction SilentlyContinue | Where-Object Path -eq $target)
    if ($app.Count -eq 1 -and [SetupWizard]::Opened($app[0].Id)) {
        if ($null -ne [Microsoft.Win32.Registry]::GetValue('HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run','LifeOS.Rewind',$null)) {
            throw 'Setup changed login startup'
        }
        Write-Host 'Finish opened one visible LifeOS window, with PATH unchanged and login startup still off.'
        return
    }
    Start-Sleep -Milliseconds 200
}
throw 'No visible native LifeOS first-run window after Finish.'
