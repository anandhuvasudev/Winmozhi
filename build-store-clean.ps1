# Run in Visual Studio Developer PowerShell on Windows.
# Clean target, native-host tests, cross-target compilation, two unsigned MSIX
# files and bundle. No signing certificate is generated and nothing is published.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$StoreVersion,
    [string]$StoreAssetsPath = 'release/store/Assets',
    [string]$ManifestPath = 'release/store/AppxManifest.xml'
)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

function Invoke-Checked([string]$Exe, [string[]]$Arguments) {
    & $Exe @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Exe failed with exit code $LASTEXITCODE" }
}

if (-not ($env:OS -eq 'Windows_NT')) { throw 'This script requires Windows and the MSVC/Windows SDK toolchain.' }
foreach ($tool in @('cargo','rustup','rustc')) {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) { throw "$tool is required" }
}
if (Get-Process -Name 'winmozhi-app','Winmozhi.UI' -ErrorAction SilentlyContinue) {
    throw 'Quit all Winmozhi instances before starting the clean build.'
}
if ($StoreVersion -notmatch '^[1-9]\d*\.(0|[1-9]\d*)\.(0|[1-9]\d*)\.0$') {
    throw 'Use a four-part Store version with revision 0, e.g. 2.0.0.0.'
}
$v = [version]$StoreVersion
if ($v.Major -gt 65535 -or $v.Minor -gt 65535 -or $v.Build -gt 65535) { throw 'Store version component exceeds 65535' }

$required = @(
    'Cargo.toml','Cargo.lock','assets/AppLogo.png','assets/WindowIcon.ico',
    'assets/corpus_exact.fst','assets/corpus_skel.fst','assets/corpus_data.bin',
    'crates/winmozhi-app/build.rs','release/stage-runtime.ps1','release/pack-store.ps1'
)
foreach ($file in $required) {
    if (-not (Test-Path $file -PathType Leaf)) { throw "Missing project file: $file" }
}
$manifest = (Resolve-Path $ManifestPath).Path
$assetRoot = (Resolve-Path $StoreAssetsPath).Path

# Validate identity and actual branding before a potentially long compile.
[xml]$xml = Get-Content -LiteralPath $manifest -Raw
$ns = [Xml.XmlNamespaceManager]::new($xml.NameTable)
$ns.AddNamespace('f','http://schemas.microsoft.com/appx/manifest/foundation/windows10')
$identity = $xml.SelectSingleNode('/f:Package/f:Identity',$ns)
if (-not $identity -or $identity.GetAttribute('Name') -cne 'AnandhuVasudev.Winmozhi' -or
    $identity.GetAttribute('Publisher') -cne 'CN=90FD2E70-7FC8-4AAC-9E2D-E6A67803C5B5') {
    throw 'Store manifest identity differs from the previously supplied listing.'
}
$assetNames = @('StoreLogo.png','Square150x150Logo.png','Square44x44Logo.png')
$assetSources = @{}
foreach ($name in $assetNames) {
    $base = Join-Path $assetRoot $name
    $scaled = Join-Path $assetRoot ($name -replace '\.png$','.scale-100.png')
    if (Test-Path $base -PathType Leaf) { $assetSources[$name] = $base }
    elseif (Test-Path $scaled -PathType Leaf) { $assetSources[$name] = $scaled }
    else { throw "Missing existing Store image $name (or its scale-100 variant) in $assetRoot" }
}
# Each run gets an isolated target and output. No dev build, prior release,
# user dictionary, registry value, or installed package is deleted.
$runId = [DateTime]::UtcNow.ToString('yyyyMMdd-HHmmss') + '-' + $PID
$out = Join-Path $PSScriptRoot "release-output\store-$StoreVersion-$runId"
$oldTarget = $env:CARGO_TARGET_DIR
$hostTriple = if ([Runtime.InteropServices.RuntimeInformation]::OSArchitecture -eq 'Arm64') {
    'aarch64-pc-windows-msvc'
} else { 'x86_64-pc-windows-msvc' }
$targets = @(
    @{ Triple='x86_64-pc-windows-msvc'; Architecture='win-x64'; Machine=0x8664 },
    @{ Triple='aarch64-pc-windows-msvc'; Architecture='win-arm64'; Machine=0xAA64 }
)
New-Item -ItemType Directory -Path $out | Out-Null
$stagedAssets = Join-Path $out 'Assets'
New-Item -ItemType Directory -Path $stagedAssets | Out-Null
foreach ($name in $assetNames) {
    Copy-Item -LiteralPath $assetSources[$name] -Destination (Join-Path $stagedAssets $name)
}
try {
    $env:CARGO_TARGET_DIR = Join-Path $PSScriptRoot "target\store-clean-$runId"
    Invoke-Checked 'rustup' @('target','add','x86_64-pc-windows-msvc','aarch64-pc-windows-msvc')
    Invoke-Checked 'cargo' @('clean')
    Invoke-Checked 'cargo' @('test','--locked','--release','--workspace','--target',$hostTriple)
    foreach ($target in $targets) {
        if ($target.Triple -ne $hostTriple) {
            Invoke-Checked 'cargo' @('test','--locked','--release','--workspace','--no-run','--target',$target.Triple)
        }
        Invoke-Checked 'cargo' @('build','--locked','--release','-p','winmozhi-app','--target',$target.Triple)
        & .\release\stage-runtime.ps1 -Target $target.Triple -Architecture $target.Architecture -ExpectedMachine $target.Machine -DistributionRoot $out
        & .\release\pack-store.ps1 -Architecture $target.Architecture -Version $StoreVersion -DistributionRoot $out -ManifestPath $manifest -AssetsPath $stagedAssets
    }
    $packages = Join-Path $out 'packages'
    New-Item -ItemType Directory -Path $packages | Out-Null
    foreach ($target in $targets) {
        $msix = Join-Path (Join-Path $out $target.Architecture) "Winmozhi-Store-$($target.Architecture).msix"
        Copy-Item -LiteralPath $msix -Destination $packages
    }
    $bundle = Join-Path $out 'Winmozhi-Store.msixbundle'
    & .\release\pack-store.ps1 -BundleDirectory $packages -BundleOutputPath $bundle
    if (-not (Test-Path $bundle -PathType Leaf)) { throw 'Expected Store bundle was not produced' }
    $hashes = foreach ($file in (@(Get-ChildItem -LiteralPath $packages -Filter '*.msix' -File) + @(Get-Item $bundle))) {
        $h = Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256
        $relative = if ($file.DirectoryName -eq $packages) { "packages/$($file.Name)" } else { $file.Name }
        "$($h.Hash.ToLowerInvariant())  $relative"
    }
    $hashes | Set-Content (Join-Path $out 'SHA256.txt') -Encoding ascii
    [pscustomobject]@{ StoreVersion=$StoreVersion; NativeHostTests=$hostTriple; OtherTargetTests='Compiled, not executed';
        Bundle=$bundle; Signing='Unsigned; not submitted' } | ConvertTo-Json | Set-Content (Join-Path $out 'build-report.json') -Encoding UTF8
    Write-Host "Store packaging output: $out"
    Write-Warning 'Native hardware runtime/upgrade testing and certification are still required. Nothing has been submitted.'
} finally {
    $env:CARGO_TARGET_DIR = $oldTarget
}
