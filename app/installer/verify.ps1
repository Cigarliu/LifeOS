# Run in a disposable, clean Windows 11 24H2 / Server 2025 x64 VM after
# build.ps1. Exercise only the installer/uninstaller. Never run LifeOS.exe.
#requires -Version 7.0
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or ![Environment]::Is64BitProcess) { throw 'Use x64 pwsh on Windows.' }
$root = Split-Path -Parent $PSScriptRoot
$version = (Select-String -LiteralPath "$root/Cargo.toml" -Pattern '^version = "(\d+\.\d+\.\d+(?:-rc\.[1-9]\d*)?)"$').Matches[0].Groups[1].Value
if ([version](($version -split '-')[0]) -le [version]'0.9.0') { throw 'Expected a version newer than the fixture.' }
$setup = (Resolve-Path -LiteralPath "$root/target/installer/LifeOS-$version-Setup-x64.exe").Path
$fixture = Join-Path $env:TEMP ("LifeOS-setup-" + [guid]::NewGuid().ToString('N'))
$previous = Join-Path $fixture 'LifeOS-0.9.0-Setup-x64.exe'
$local = [Environment]::GetFolderPath('LocalApplicationData')
$appDir = Join-Path $local 'Programs\LifeOS'
$exe = Join-Path $appDir 'LifeOS.exe'
$uninstaller = Join-Path $appDir 'unins000.exe'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'LifeOS.lnk'
$profileDir = Join-Path $local 'LifeOS'
$archiveDir = Join-Path $profileDir 'Rewind'
$history = Join-Path $archiveDir 'history.db'
$entry = 'Microsoft\Windows\CurrentVersion\Uninstall\LifeOS.Rewind_is1'
$userKey = "HKCU:\Software\$entry"
$machineKeys = @("HKLM:\Software\$entry", "HKLM:\Software\WOW6432Node\$entry")
$run = 'HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run'

function Assert-NoStartup {
    if ($null -ne [Microsoft.Win32.Registry]::GetValue($run, 'LifeOS.Rewind', $null) -or
        (Get-Process -Name LifeOS -ErrorAction SilentlyContinue)) {
        throw 'Unexpected LifeOS login entry or running process.'
    }
    foreach ($key in $machineKeys) {
        if (Test-Path -LiteralPath $key) { throw 'Unexpected machine-wide registration.' }
    }
}

function Invoke-SetupCheck([string]$File, [switch]$ExpectBusy) {
    $flags = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
    if ($File -ne $uninstaller) { $flags += '/SP-' }
    $process = Start-Process -FilePath $File -ArgumentList $flags -PassThru
    try {
        if (!$process.WaitForExit(90000)) { throw "Timeout running $File" }
        if (($process.ExitCode -ne 0) -ne $ExpectBusy.IsPresent) {
            throw "Unexpected exit code $($process.ExitCode) from $File"
        }
    } finally { $process.Dispose() }
    Assert-NoStartup
    if ((Get-FileHash -LiteralPath $history).Hash -ne $historyHash) {
        throw 'Setup modified the history fixture.'
    }
}

function Assert-Installed([string]$ExpectedVersion) {
    $registration = Get-ItemProperty -LiteralPath $userKey
    if ($registration.DisplayVersion -ne $ExpectedVersion -or
        $registration.InstallLocation.TrimEnd('\') -ne $appDir -or
        $registration.UninstallString.Trim('"') -ne $uninstaller -or
        @(Get-ChildItem -LiteralPath $appDir -Filter 'unins*.exe').Count -ne 1) {
        throw 'Incorrect current-user install location, version or uninstaller.'
    }
    if (!(Test-Path -LiteralPath $shortcut -PathType Leaf) -or
        (New-Object -ComObject WScript.Shell).CreateShortcut($shortcut).TargetPath -ne $exe) {
        throw 'Invalid Start menu shortcut.'
    }
    foreach ($name in 'LifeOS.exe', 'LICENSE.txt', 'NOTICE.txt', 'README.md') {
        if ((Get-FileHash -LiteralPath "$appDir/$name").Hash -ne (Get-FileHash -LiteralPath "$root/release/$name").Hash) {
            throw "Installed $name differs from the portable release."
        }
    }
}

function Assert-Removed {
    # The uninstaller's temporary copy deletes the original after it exits.
    for ($n = 0; $n -lt 100 -and (Test-Path -LiteralPath $appDir); $n++) {
        Start-Sleep -Milliseconds 100
    }
    foreach ($path in $userKey, $shortcut, $appDir) {
        if (Test-Path -LiteralPath $path) { throw "Uninstall left $path" }
    }
}

# Fail before touching an existing user installation, startup setting or profile.
Assert-NoStartup
foreach ($path in $appDir, $shortcut, $profileDir, $userKey, $fixture) {
    if (Test-Path -LiteralPath $path) { throw "Use a clean Windows VM. Found $path" }
}
if (Select-String -LiteralPath "$PSScriptRoot/LifeOS.iss" -Pattern '^\s*\[(UninstallRun|Registry)\]') {
    throw 'Unexpected process launch or registration section.'
}

$scriptText = Get-Content "$PSScriptRoot/LifeOS.iss" -Raw
$runs = [regex]::Matches($scriptText, '(?ims)^\[Run\]\s*(.+?)(?=^\[|\z)')
$expected = @(
    'Filename: "{app}\LifeOS.exe"; WorkingDir: "{app}"; Flags: nowait runascurrentuser; Check: UpdateRequested'
    'Filename: "{app}\LifeOS.exe"; WorkingDir: "{app}"; Description: "{cm:LaunchProgram,LifeOS}"; Flags: nowait postinstall skipifsilent runascurrentuser; Check: ManualLaunch'
)
if ($runs.Count -ne 1 -or ($runs[0].Groups[1].Value.Trim() -split '\r?\n' -join "`n") -cne ($expected -join "`n")) {
    throw 'Expected an update restart and an optional checked launch for interactive installs only.'
}

$historyHash = $null
try {
    # The older version is a local fixture built from the same ISS, never shipped.
    & "$PSScriptRoot/build.ps1" -FixtureDirectory $fixture
    New-Item -ItemType Directory -Path $archiveDir -Force | Out-Null
    Set-Content -LiteralPath $history -Value ([guid]::NewGuid().ToString()) -Encoding ascii
    $historyHash = (Get-FileHash -LiteralPath $history).Hash
    Invoke-SetupCheck $setup
    Assert-Installed $version
    Invoke-SetupCheck $uninstaller
    Assert-Removed
    Invoke-SetupCheck $previous
    Assert-Installed '0.9.0'

    # Simulate an active tray instance without starting the resident process.
    $created = $false
    $mutex = [Threading.Mutex]::new($false, 'Local\LifeOS.Rewind.4', [ref]$created)
    try {
        if (!$created) { throw 'Another LifeOS instance owns the test mutex.' }
        Invoke-SetupCheck $setup -ExpectBusy
        Assert-Installed '0.9.0'
        Invoke-SetupCheck $uninstaller -ExpectBusy
        Assert-Installed '0.9.0'
    } finally { $mutex.Dispose() }

    # A stale payload makes a metadata-only upgrade fail the hash comparison.
    Set-Content -LiteralPath $exe -Value 'Old test payload' -Encoding ascii
    Invoke-SetupCheck $setup
    Assert-Installed $version
    Invoke-SetupCheck $setup
    Assert-Installed $version
    Invoke-SetupCheck $uninstaller
    Assert-Removed
    Write-Host "Verified per-user setup, busy rejection, 0.9.0 fixture -> $version, reinstall and archive-preserving uninstall."
} finally {
    # Remove only the generated fixture. Never recursively remove profile data.
    if ($historyHash -and (Test-Path -LiteralPath $history) -and
        (Get-FileHash -LiteralPath $history).Hash -eq $historyHash) {
        Remove-Item -LiteralPath $history
        [IO.Directory]::Delete($archiveDir, $false)
        [IO.Directory]::Delete($profileDir, $false)
    }
    if (Test-Path -LiteralPath $fixture) { Remove-Item -LiteralPath $fixture -Recurse -Force }
}
