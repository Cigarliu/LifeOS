# Run from app/ in a Windows SDK 26100+ developer environment.
$ErrorActionPreference = 'Stop'
$version = (Select-String -Path Cargo.toml -Pattern '^version = "([0-9.]+(?:-rc\.[1-9]\d*)?)"$').Matches[0].Groups[1].Value
if (!$version) { throw 'Missing version' }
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
 xmlns:uap11="http://schemas.microsoft.com/appx/manifest/uap/windows10/11"
 xmlns:desktop="http://schemas.microsoft.com/appx/manifest/desktop/windows10"
 xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"
 IgnorableNamespaces="uap uap11 desktop rescap">
 <Identity Name="LifeOS.Rewind.Test" Publisher="CN=LifeOS, OID.2.25.311729368913984317654407730594956997722=1" Version="$(($version -split '-')[0]).0" ProcessorArchitecture="x64" />
 <Properties>
  <DisplayName>LifeOS</DisplayName>
  <PublisherDisplayName>LifeOS</PublisherDisplayName>
  <Logo>Assets\Logo50.png</Logo>
 </Properties>
 <Dependencies><TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.26100.0" MaxVersionTested="10.0.26100.0" /></Dependencies>
 <Resources><Resource Language="zh-CN" /><Resource Language="en-US" /></Resources>
 <Applications>
  <Application Id="LifeOS" Executable="LifeOS.exe" EntryPoint="Windows.FullTrustApplication">
   <uap:VisualElements DisplayName="LifeOS Rewind Test" Description="Local visual history" BackgroundColor="#151D2E"
      Square44x44Logo="Assets\Logo44.png" Square150x150Logo="Assets\Logo150.png" />
   <Extensions>
    <desktop:Extension Category="windows.startupTask" Executable="LifeOS.exe" EntryPoint="Windows.FullTrustApplication">
     <desktop:StartupTask TaskId="LifeOSRewind" Enabled="false" DisplayName="LifeOS Rewind" />
    </desktop:Extension>
   </Extensions>
  </Application>
 </Applications>
 <Capabilities>
  <uap11:Capability Name="graphicsCaptureWithoutBorder" />
  <rescap:Capability Name="runFullTrust" />
 </Capabilities>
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
        $payload = $package.GetEntry('LifeOS.exe').Open()
        try {
            if ((Get-FileHash -InputStream $payload).Hash -ne (Get-FileHash $Application).Hash) {
                throw 'Portable and embedded binary differ.'
            }
        } finally { $payload.Dispose() }
        $reader = [IO.StreamReader]::new($package.GetEntry('AppxManifest.xml').Open())
        try { [xml]$manifest = $reader.ReadToEnd() } finally { $reader.Dispose() }
        $login = $manifest.GetElementsByTagName('StartupTask','http://schemas.microsoft.com/appx/manifest/desktop/windows10')
        if ($login.Count -ne 1 -or $login.Item(0).GetAttribute('Enabled') -ne 'false') { throw 'Login must be opt-in' }
        $cap = $manifest.GetElementsByTagName('Capability','http://schemas.microsoft.com/appx/manifest/uap/windows10/11')
        if ($cap.Count -ne 1 -or $cap.Item(0).GetAttribute('Name') -ne 'graphicsCaptureWithoutBorder') {
            throw 'Missing borderless capture capability.'
        }
    } finally { $package.Dispose() }
}


$stage = Join-Path $env:TEMP ("LifeOS-" + [guid]::NewGuid().ToString('N'))
$dir = New-Item -ItemType Directory -Path target/package -Force
$name = "LifeOS-$version-x64.msix"
$path = Join-Path $dir.FullName $name
try {
    New-TestMsix $stage (Resolve-Path release/LifeOS.exe).Path $path
    $hash = (Get-FileHash $path).Hash.ToLowerInvariant()
    "$hash  $name" | Set-Content -Encoding ascii target/package/SHA256SUMS
    Copy-Item release/COMMIT,README.md,GATES.md target/package
    Write-Host "Verified package identity, capture capability and identical EXE. MSIX SHA256 $hash"
} finally {
    if (Test-Path $stage) { Remove-Item -LiteralPath $stage -Recurse -Force }
}
