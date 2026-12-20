# Optional: only run when a final Rust desktop manifest and Store assets have been supplied.
[CmdletBinding(DefaultParameterSetName='Pack')]
param(
    [Parameter(Mandatory,ParameterSetName='Pack')][ValidateSet('win-x64','win-arm64')][string]$Architecture,
    [Parameter(Mandatory,ParameterSetName='Pack')][string]$Version,
    [Parameter(Mandatory,ParameterSetName='Bundle')][string]$BundleDirectory,
    [Parameter(ParameterSetName='Bundle')][string]$BundleOutputPath = 'Winmozhi-Store.msixbundle',
    [Parameter(ParameterSetName='Pack')][string]$DistributionRoot = 'dist',
    [Parameter(ParameterSetName='Pack')][string]$ManifestPath,
    [Parameter(ParameterSetName='Pack')][string]$AssetsPath
)
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
$sdk = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
# MakeAppx x64 runs on both x64 and current ARM64 Windows via emulation; prefer native.
$hostArch = if ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -eq 'Arm64') { 'arm64' } else { 'x64' }
$makeappx = Get-ChildItem -LiteralPath $sdk -Directory |
    Where-Object Name -Match '^\d+\.\d+\.\d+\.\d+$' |
    Sort-Object { [version]$_.Name } -Descending |
    ForEach-Object {
        $native = Join-Path $_.FullName "$hostArch\makeappx.exe"
        $x64 = Join-Path $_.FullName 'x64\makeappx.exe'
        if (Test-Path $native) { $native } elseif (Test-Path $x64) { $x64 }
    } | Select-Object -First 1
if (-not $makeappx) { throw 'MakeAppx not found; install the Windows SDK' }
if ($PSCmdlet.ParameterSetName -eq 'Bundle') {
    $folder = (Resolve-Path $BundleDirectory).Path
    $files = @(Get-ChildItem -LiteralPath $folder -File)
    if ($files.Count -ne 2 -or
        $files.Name -notcontains 'Winmozhi-Store-win-x64.msix' -or
        $files.Name -notcontains 'Winmozhi-Store-win-arm64.msix') { throw 'Expected exactly the two matching native MSIX packages' }
    & $makeappx bundle /d $folder /p $BundleOutputPath
    if ($LASTEXITCODE -ne 0) { throw 'MSIX bundle failed' }
    return
}
if ($Version -notmatch '^[1-9]\d*\.(0|[1-9]\d*)\.(0|[1-9]\d*)\.0$') {
    throw 'Use a four-part Store version with a nonzero major and zero revision, e.g. 2.0.0.0'
}
$v = [version]$Version
if ($v.Major -gt 65535 -or $v.Minor -gt 65535 -or $v.Build -gt 65535) { throw 'Store version component exceeds 65535' }
# Store identity matches the manifest supplied by the owner. If Partner Center shows
# a different identity, update this validation deliberately, never silently.
$root = Join-Path $PSScriptRoot 'store'
$manifest = if ($ManifestPath) { $ManifestPath } else { Join-Path $root 'AppxManifest.xml' }
$assets = if ($AssetsPath) { $AssetsPath } else { Join-Path $root 'Assets' }
if (-not (Test-Path $manifest -PathType Leaf) -or -not (Test-Path $assets -PathType Container)) {
    throw 'Supply release/store/AppxManifest.xml (finalized Rust full-trust manifest) and release/store/Assets before requesting Store packaging.'
}
$raw = Get-Content -LiteralPath $manifest -Raw
if ($raw -match '\$target(name|entrypoint)token\$|\$targetnametoken\$|\$targetentrypoint\$|x-generate') {
    throw 'The old VS template is unresolved. Supply a finalized Rust MSIX manifest.'
}
[xml]$xml = $raw
$ns = [Xml.XmlNamespaceManager]::new($xml.NameTable)
$ns.AddNamespace('f','http://schemas.microsoft.com/appx/manifest/foundation/windows10')
$identity = $xml.SelectSingleNode('/f:Package/f:Identity',$ns)
$application = @($xml.SelectNodes('/f:Package/f:Applications/f:Application',$ns))
if (-not $identity -or $identity.GetAttribute('Name') -cne 'AnandhuVasudev.Winmozhi' -or
    $identity.GetAttribute('Publisher') -cne 'CN=90FD2E70-7FC8-4AAC-9E2D-E6A67803C5B5') {
    throw 'Store identity does not match the supplied original manifest'
}
if ($application.Count -ne 1 -or $application[0].GetAttribute('Id') -cne 'App' -or
    $application[0].GetAttribute('Executable') -ine 'winmozhi-app.exe' -or
    $application[0].GetAttribute('EntryPoint') -cne 'Windows.FullTrustApplication') {
    throw 'Expected finalized manifest for the original App ID and Rust full-trust EXE at package root'
}
$identity.SetAttribute('Version',$Version)
$identity.SetAttribute('ProcessorArchitecture',($Architecture -replace '^win-',''))
$dir = Join-Path $DistributionRoot $Architecture
$stage = Join-Path $dir 'store-stage'
if (Test-Path $stage) { throw 'Store staging already exists; use fresh build output' }
New-Item -ItemType Directory -Path $stage | Out-Null
Copy-Item -Path "$dir\payload\*" -Destination $stage -Recurse -Force
$stageAssets = Join-Path $stage 'Assets'
New-Item -ItemType Directory -Path $stageAssets -Force | Out-Null
Get-ChildItem -LiteralPath $assets | ForEach-Object {
    Copy-Item -LiteralPath $_.FullName -Destination $stageAssets -Recurse -Force
}
foreach ($name in @('StoreLogo.png','Square150x150Logo.png','Square44x44Logo.png')) {
    $base = Join-Path $stageAssets $name
    $scaled = Join-Path $stageAssets ($name -replace '\.png$','.scale-100.png')
    if (-not (Test-Path $base -PathType Leaf)) {
        if (-not (Test-Path $scaled -PathType Leaf)) { throw "Missing Store asset $name" }
        Copy-Item -LiteralPath $scaled -Destination $base
    }
}
# This packaging step does not regenerate PRI. Use validated base assets and existing
# architecture-matched resources from the runtime payload; do not overwrite its PRI.
$xml.Save((Join-Path $stage 'AppxManifest.xml'))
& $makeappx pack /d $stage /p (Join-Path $dir "Winmozhi-Store-$Architecture.msix")
if ($LASTEXITCODE -ne 0) { throw 'MSIX packaging failed' }
