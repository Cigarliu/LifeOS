# Run after app/release has been populated and the portable executable tested.
# Only verify.ps1 supplies a temporary directory for its older-version fixture.
#requires -Version 7.0
param([string]$FixtureDirectory)
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'Use Windows x64 with Inno Setup 6.3+.' }
$root = Split-Path -Parent $PSScriptRoot
$version = (Select-String -LiteralPath "$root/Cargo.toml" -Pattern '^version = "(\d+\.\d+\.\d+(?:-rc\.[1-9]\d*)?)"$').Matches[0].Groups[1].Value
if (!$version) { throw 'Missing Cargo version.' }
$directory = Join-Path $root 'target/installer'
if ($FixtureDirectory) {
    if (Test-Path -LiteralPath $FixtureDirectory) { throw 'Fixture output must be a fresh directory.' }
    $directory = $FixtureDirectory
    $version = '0.9.0'
}

$iscc = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6/ISCC.exe'
if (!(Test-Path -LiteralPath $iscc -PathType Leaf)) {
    $iscc = (Get-Command ISCC.exe -CommandType Application -ErrorAction Stop).Source
}
$exe = Join-Path $root 'release/LifeOS.exe'
$image = [IO.File]::ReadAllBytes($exe)
$pe = [BitConverter]::ToInt32($image, 0x3c)
if ([BitConverter]::ToUInt16($image, 0) -ne 0x5a4d -or
    [BitConverter]::ToUInt32($image, $pe) -ne 0x4550 -or
    [BitConverter]::ToUInt16($image, $pe + 4) -ne 0x8664) {
    throw 'Expected the x64 Windows release payload.'
}
$output = (New-Item -ItemType Directory -Force -Path $directory).FullName
$setup = Join-Path $output "LifeOS-$version-Setup-x64.exe"
$resourceVersion = ($version -split '-')[0] + '.0'
& $iscc '/Qp' "/DResourceVersion=$resourceVersion" "/DAppVersion=$version" "/O$output" "$PSScriptRoot/LifeOS.iss"
if ($LASTEXITCODE -ne 0 -or !(Test-Path -LiteralPath $setup -PathType Leaf)) {
    throw "Inno Setup compilation failed ($LASTEXITCODE)."
}
$resource = [Diagnostics.FileVersionInfo]::GetVersionInfo($setup)
if ("$($resource.FileMajorPart).$($resource.FileMinorPart).$($resource.FileBuildPart).$($resource.FilePrivatePart)" -ne $resourceVersion) {
    throw 'Unexpected setup version resource.'
}
if ($resource.LegalCopyright.TrimEnd() -ne 'Copyright (c) 2026 Cigarliu and LifeOS contributors' -or $resource.CompanyName.TrimEnd() -ne 'Cigarliu') {
    throw 'Unexpected publisher or copyright in installer metadata.'
}
Write-Host "Built $setup SHA256 $((Get-FileHash -LiteralPath $setup).Hash)"
