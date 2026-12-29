#requires -Version 7.0
# Optional VVC research tools. No install, no changes to PATH or LifeOS.
[CmdletBinding()]
param()
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'Windows x64 required' }

$target = Join-Path $PSScriptRoot 'target'
$destination = Join-Path $target 'vvc'
if (Test-Path -LiteralPath $destination) { throw 'target/vvc already exists. Move it aside before a new build.' }
New-Item -Path $target -ItemType Directory -Force | Out-Null
$work = Join-Path $target ('build-' + [guid]::NewGuid().ToString('N').Substring(0, 10))
New-Item -Path $work -ItemType Directory | Out-Null
try {
    $output = Join-Path $work 'out'
    New-Item -Path $output -ItemType Directory | Out-Null
    $sources = @(
        @{ name = 'vvenc'; tag = 'v1.14.0'; sha = '9428ea8636ae7f443ecde89999d16b2dfc421524' }
        @{ name = 'vvdec'; tag = 'v3.3.0'; sha = 'fa9cc9ddea5fa714641cc24b5904b69512f7e218' }
    )
    foreach ($upstream in $sources) {
        $name = $upstream.name
        $url = "https://github.com/fraunhoferhhi/$name"
        $app = "${name}app"
        $src = Join-Path $work $name
        $build = Join-Path $work "$name-build"
        git init --quiet $src
        if ($LASTEXITCODE) { throw "git init $name failed" }
        git -C $src fetch --quiet --depth=1 --no-tags "$url.git" $upstream.sha
        if ($LASTEXITCODE) { throw "Could not fetch $name" }
        $resolved = git -C $src rev-parse FETCH_HEAD
        if ($LASTEXITCODE -or $resolved -cne $upstream.sha) { throw "Commit mismatch for $name" }
        git -C $src checkout --quiet --detach $resolved
        if ($LASTEXITCODE) { throw "Could not check out $name" }
        $prefix = $name.ToUpperInvariant()
        $settings = @(
            '-DBUILD_SHARED_LIBS=OFF'
            '-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded'
            "-D${prefix}_ENABLE_WERROR=OFF"
            "-D${prefix}_ENABLE_LINK_TIME_OPT=OFF"
            "-D${prefix}_TOPLEVEL_OUTPUT_DIRS=OFF"
        )
        if ($name -eq 'vvenc') { $settings += '-DVVENC_ENABLE_THIRDPARTY_JSON=OFF' }
        cmake -S $src -B $build -A x64 @settings
        if ($LASTEXITCODE) { throw "Could not configure $name" }
        cmake --build $build --config Release --target $app --parallel 4
        if ($LASTEXITCODE) { throw "Could not build $app" }
        $exe = @(Get-ChildItem -Path (Join-Path $build 'bin') -Filter "$app.exe" -File -Recurse)
        if ($exe.Count -ne 1) { throw "Expected one $app.exe" }
        Copy-Item -LiteralPath $exe[0].FullName -Destination $output
        Copy-Item -LiteralPath (Join-Path $src 'LICENSE.txt') -Destination (Join-Path $output "LICENSE-$name.txt")
        "$app.exe   $url/tree/$resolved   $($upstream.tag)   Clear BSD" |
            Add-Content -Path (Join-Path $output PROVENANCE.txt) -Encoding ascii
    }
    $manifest = Get-ChildItem $output -File | Sort-Object Name | ForEach-Object {
        "$((Get-FileHash -Algorithm SHA256 -LiteralPath $_.FullName).Hash.ToLowerInvariant())  $($_.Name)"
    }
    $manifest | Set-Content -Path (Join-Path $output SHA256SUMS.txt) -Encoding ascii
    [System.IO.Directory]::Move($output, $destination)
    $env:LIFEOS_VVENC = Join-Path $destination 'vvencapp.exe'
    $env:LIFEOS_VVDEC = Join-Path $destination 'vvdecapp.exe'
    Write-Host "VVC ready under $destination. G enabled for this PowerShell session."
} finally {
    Remove-Item -LiteralPath $work -Recurse -Force
}
