param([switch]$Packed)
$ErrorActionPreference = 'Stop'
$root = 'release'
if ($Packed) {
  $archive = 'target/upx.zip'
  Invoke-WebRequest 'https://github.com/upx/upx/releases/download/v5.2.1/upx-5.2.1-win64.zip' -OutFile $archive -MaximumRetryCount 2
  if ((Get-FileHash $archive).Hash -ne 'EABC6792A347D45E945BE7748423E7868FD01B0D2BCAA2F4B1031FD71FF69BDA') {throw 'UPX package hash mismatch'}
  Expand-Archive $archive target/upx -Force
  $upx = Resolve-Path 'target/upx/upx-5.2.1-win64/upx.exe'
  $root = 'target/packed'
  New-Item -ItemType Directory -Force $root | Out-Null
  Copy-Item release/* $root
  & $upx --best --lzma "$root/LifeOS.exe"
  if ($LASTEXITCODE) {throw 'UPX compression failed'}
  & $upx -t "$root/LifeOS.exe"
  if ($LASTEXITCODE) {throw 'UPX self-test failed'}
  if ((Get-Item "$root/LifeOS.exe").Length -ge (Get-Item release/LifeOS.exe).Length) {throw 'No compression gain'}
}
$exe = (Resolve-Path "$root/LifeOS.exe").Path
$hash = (Get-FileHash $exe).Hash.ToLowerInvariant()
"$hash  LifeOS.exe" | Set-Content -Encoding ascii "$root/SHA256SUMS"
$timer = [System.Diagnostics.Stopwatch]::StartNew()
# Do not enter the desktop session or read the runner's screen.
$p = Start-Process -FilePath $exe -ArgumentList '--verify-ocr','qa/samples/desk.gray','验收报告' -WorkingDirectory (Get-Location).Path -PassThru
if (!$p.WaitForExit(60000)) { $p.Kill($true); throw 'Inference timeout' }
if ($p.ExitCode -ne 0) {throw "OCR smoke check failed $($p.ExitCode)"}
$timer.Stop()
Write-Host "Actual EXE offline test OK. Full / reuse / edit. $($timer.ElapsedMilliseconds) ms including process startup."
Write-Host "Packed=$Packed bytes=$((Get-Item $exe).Length) sha256=$hash"
if ((Get-ChildItem "$root/*.exe").Count -ne 1) {throw 'Expected a single executable'}
