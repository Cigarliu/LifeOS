# Exercise the same GPUI window as the user, backed by isolated synthetic records.
# Windows Server runners do not guarantee an interactive desktop.
[CmdletBinding()]
param([string]$Exe = (Join-Path $PSScriptRoot '../target/release/lifeos.exe'))
$ErrorActionPreference='Stop'
$base=Join-Path ([IO.Path]::GetTempPath()) ('LifeOS-window-'+[guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $base | Out-Null
try {
    $report=Join-Path $base 'report.txt'
    $p=Start-Process -FilePath (Resolve-Path $Exe).Path -WorkingDirectory $base -PassThru -ArgumentList @('--ui-check',('"'+$report+'"'))
    if (!$p.WaitForExit(45000)) {
        $p.Kill()
        $p.WaitForExit()
        if (Test-Path $report) { Get-Content $report }
        throw 'GPUI did not finish within 45s. Verify desktop access and rendering.'
    }
    if (!(Test-Path $report)) { throw "No GPUI result, exit $($p.ExitCode)" }
    $text=Get-Content -Raw -Encoding utf8 $report
    Write-Host $text
    if ($text -match 'Basic (Render Driver|Display Adapter).*硬件渲染') {throw 'Software adapter was labeled as hardware'}
    if ($p.ExitCode -ne 0 -or $text -notmatch '(?m)^UI CHECK PASS\s*$') {throw 'GPUI probe incomplete'}
} finally {
    Remove-Item -Recurse -Force -LiteralPath $base
}
