#requires -Version 7.0
param([switch]$Packed)
$ErrorActionPreference = 'Stop'

function Test-LifeOSImage([string]$Image, [string]$Stage) {
  $resource = [Diagnostics.FileVersionInfo]::GetVersionInfo($Image)
  if ($resource.ProductName -ne 'LifeOS' -or $resource.CompanyName -ne 'Cigarliu' -or
      $resource.LegalCopyright -ne 'Copyright (c) 2026 Cigarliu and LifeOS contributors' -or
      ($Packed -and ($resource.ProductVersion -ne $version -or $resource.FileVersion -ne $version))) {
    throw "$Stage Windows version resource mismatch"
  }
  # The real Windows executable performs full, reused and edited OCR on a
  # fixed synthetic fixture. No desktop session or capture APIs are needed.
  $timer = [System.Diagnostics.Stopwatch]::StartNew()
  $p = Start-Process -FilePath $Image -ArgumentList '--verify-ocr','qa/samples/desk.gray','验收报告' -WorkingDirectory (Get-Location).Path -PassThru
  try {
    if (!$p.WaitForExit(60000)) { $p.Kill($true); throw "$Stage inference timeout" }
    if ($p.ExitCode -ne 0) { throw "$Stage OCR smoke check failed $($p.ExitCode)" }
  } finally {
    $p.Dispose()
  }
  $timer.Stop()
  Write-Host "$Stage EXE offline test OK. Full / reuse / edit. $($timer.ElapsedMilliseconds) ms including process startup."
}

function Assert-LifeOSBuild([string]$Path, [string]$Commit, [string]$BuildId) {
  $content = [Text.Encoding]::UTF8.GetString([IO.File]::ReadAllBytes($Path))
  if (!$content.Contains($Commit) -or !$content.Contains($BuildId)) {
    throw 'Executable does not contain the checked-out commit and display version'
  }
}

$exe = (Resolve-Path 'release/LifeOS.exe').Path
if (@(Get-ChildItem 'release/*.exe').Count -ne 1) {throw 'Expected a single executable'}
if (Test-Path 'release/SHA256SUMS') { Remove-Item -LiteralPath 'release/SHA256SUMS' }
if (Test-Path 'release/UPX.json') { Remove-Item -LiteralPath 'release/UPX.json' }
$bytes = (Get-Item $exe).Length
if ($Packed) {
  $commit = $env:GITHUB_SHA
  if ($commit -cnotmatch '^[0-9a-f]{40}$' -or (Get-Content -Raw 'release/COMMIT').Trim() -cne $commit) {throw 'Missing or stale build commit'}
  $version = (Select-String -LiteralPath 'Cargo.toml' -Pattern '^version = "(\d+\.\d+\.\d+(?:-rc\.[1-9]\d*)?)"$').Matches[0].Groups[1].Value
  if (!$version) {throw 'Missing Cargo version'}
  $buildId = "$version · $($commit.Substring(0,8))"
  Assert-LifeOSBuild $exe $commit $buildId
}
Test-LifeOSImage $exe 'Original'
$hash = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash

if ($Packed) {
  # Stage privately outside release/. Everything downstream, including
  # Setup, the updater and SHA256SUMS, consumes the same validated image.
  $work = (New-Item -ItemType Directory -Path "target/packing-$([guid]::NewGuid().ToString('N'))").FullName
  try {
    $archive = Join-Path $work 'upx.zip'
    $ProgressPreference = 'SilentlyContinue'
    Invoke-WebRequest 'https://github.com/upx/upx/releases/download/v5.2.1/upx-5.2.1-win64.zip' -OutFile $archive -MaximumRetryCount 2
    if ((Get-FileHash $archive -Algorithm SHA256).Hash -ne 'EABC6792A347D45E945BE7748423E7868FD01B0D2BCAA2F4B1031FD71FF69BDA') {throw 'UPX package hash mismatch'}
    Expand-Archive -LiteralPath $archive -DestinationPath $work
    $upx = Join-Path $work 'upx-5.2.1-win64/upx.exe'
    $image = Join-Path $work 'LifeOS.exe'
    $timer = [System.Diagnostics.Stopwatch]::StartNew()
    $originalHash = $hash
    $options = @('--ultra-brute', '--lzma')
    & $upx @options -o $image $exe
    if ($LASTEXITCODE) {throw 'UPX compression failed'}
    $timer.Stop()
    & $upx -t $image
    if ($LASTEXITCODE) {throw 'UPX self-test failed'}
    # UPX reconstructs PE headers on extraction. Check identity rather than
    # assuming the resulting file has the same byte layout as the input.
    $restored = Join-Path $work 'restored.exe'
    & $upx -d -o $restored $image
    if ($LASTEXITCODE) {throw 'UPX extraction failed'}
    Assert-LifeOSBuild $restored $commit $buildId
    $size = (Get-Item -LiteralPath $image).Length
    if ($size -le 0 -or $size -ge $bytes) {throw 'No compression gain'}
    $hash = (Get-FileHash -LiteralPath $image -Algorithm SHA256).Hash
    Test-LifeOSImage $image 'UPX'
    [IO.File]::Move($image, $exe, $true)
    $result = "UPX 5.2.1 --ultra-brute --lzma | $bytes to $size bytes | $($timer.ElapsedMilliseconds) ms"
    Write-Host $result
    if ($env:GITHUB_STEP_SUMMARY) { $result >> $env:GITHUB_STEP_SUMMARY }
  } finally {
    Remove-Item -LiteralPath $work -Recurse -Force
  }
}
if ((Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ne $hash) {throw 'Release image changed after validation'}
$hash = $hash.ToLowerInvariant()
if ($Packed) {
  [ordered]@{
    version = $version
    commit = $commit
    packed_sha256 = $hash
    original_sha256 = $originalHash.ToLowerInvariant()
    original_bytes = $bytes
    packed_bytes = $size
    upx_version = '5.2.1'
    options = $options
    restored_build_id = $buildId
  } | ConvertTo-Json | Set-Content -Encoding utf8NoBOM -LiteralPath 'release/UPX.json'
}
"$hash  LifeOS.exe" | Set-Content -Encoding ascii 'release/SHA256SUMS'
Write-Host "Packed=$Packed bytes=$((Get-Item $exe).Length) sha256=$hash"
