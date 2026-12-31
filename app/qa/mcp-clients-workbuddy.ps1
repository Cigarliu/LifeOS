<#
  Exercise the unmodified MCP client bundled with Tencent WorkBuddy Desktop.
  No model account, browser login or installed WorkBuddy profile is used.
  Run in an isolated Windows job with no secrets. The installer is *never*
  executed: only its bundled client files are unpacked under RUNNER_TEMP.
  https://www.workbuddy.cn/docs/workbuddy/Download-History
#>
param([string] $Exe, [string] $HomeDir, [switch] $Prepare)
$ErrorActionPreference = 'Stop'
$base = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [IO.Path]::GetTempPath() }
$dir = Join-Path $base 'lifeos-qa-workbuddy-5.13.2'
$package = Join-Path $dir 'WorkBuddy.exe'
$hash = 'b0d42262b1c6f0bdc6a87ec09c2af24e4b792c8027da1dd281064292045c110b'
$url = 'https://acc-1258344699.cos.ap-guangzhou.myqcloud.com/workbuddy/saas/win32-x64-user/WorkBuddy-win32-x64-user-5.13.2.46730741-396a5079.exe'
$folder = 'versions/5.13.2/resources/app.asar.unpacked/cli'
$cli = Join-Path $dir "$folder/dist/codebuddy-lite-wb.mjs"
if (!(Test-Path $cli)) {
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    & curl.exe --fail --location --silent --show-error --connect-timeout 25 --max-time 360 --retry 2 --retry-max-time 450 --proto '=https' --proto-redir '=https' --output $package $url
    if ($LASTEXITCODE -ne 0 -or (Get-FileHash $package).Hash -ne $hash) {
        throw 'WorkBuddy download unavailable or unexpected installer digest'
    }
    $signed = Get-AuthenticodeSignature -FilePath $package
    if ($signed.SignerCertificate.Subject -notlike '*Tencent*') { throw 'Unexpected WorkBuddy publisher' }
    Write-Host "Tencent WorkBuddy Desktop 5.13.2 installer SHA-256 matched. Authenticode status $($signed.Status)."
    & 7z e -y "-o$dir" $package '$PLUGINSDIR/app-64.7z' | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Cannot unpack WorkBuddy installer' }
    & 7z x -y "-o$dir" (Join-Path $dir 'app-64.7z') "$folder/*" | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Cannot extract the WorkBuddy desktop MCP client' }
}
if ((Get-FileHash $cli).Hash -ne '25c72b6d15a8c84f7ab28f6acf7a1da62ff4c3866e20b12840f41670f9ffc7b2') {
    throw 'Unexpected WorkBuddy CLI digest'
}
if ($Prepare) {
    if ($env:GITHUB_ENV) { Add-Content -LiteralPath $env:GITHUB_ENV -Value "LIFEOS_WB_CLI=$cli" -Encoding utf8 }
    return
}
if (!$Exe -or !$HomeDir) { throw 'Pass -Exe and an isolated -HomeDir' }
& python -X utf8 (Join-Path $PSScriptRoot 'mcp-clients-workbuddy.py') --cli $cli --exe $Exe --home $HomeDir
if ($LASTEXITCODE -ne 0) { throw 'WorkBuddy desktop MCP health check did not pass' }
