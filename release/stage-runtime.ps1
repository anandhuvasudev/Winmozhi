# Package runtime using a clean Cargo target directory, preserving runtime locale directories.
param(
    [Parameter(Mandatory)][string]$Target,
    [Parameter(Mandatory)][ValidateSet('win-x64','win-arm64')][string]$Architecture,
    [Parameter(Mandatory)][uint16]$ExpectedMachine,
    [string]$DistributionRoot = "dist"
)
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
$raw = & cargo metadata --locked --no-deps --format-version 1
if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed' }
$metadata = ($raw -join "`n") | ConvertFrom-Json
$app = @($metadata.packages | Where-Object name -eq 'winmozhi-app')
if ($app.Count -ne 1 -or $app[0].version -notmatch '^\d+\.\d+\.\d+$') { throw 'Expected a stable numeric app version' }
$version = $app[0].version
$profile = Join-Path $metadata.target_directory "$Target\release"
$destination = Join-Path $DistributionRoot $Architecture
$payload = Join-Path $destination 'payload'
if (Test-Path $destination) { throw "Output already exists; use a fresh build directory: $destination" }
New-Item -ItemType Directory -Path $payload -Force | Out-Null

# windows-reactor-setup stages all private runtime files next to the EXE.
# Preserve the complete file and directory layout, except Cargo's internal outputs.
$cargoDirs = @('.fingerprint','build','deps','examples','incremental')
Get-ChildItem -LiteralPath $profile -Force | ForEach-Object {
    if ($_.Name.StartsWith('.')) { return }
    if ($_.PSIsContainer) {
        if ($_.Name -notin $cargoDirs) {
            Copy-Item -LiteralPath $_.FullName -Destination $payload -Recurse -Force
        }
    } elseif ($_.Extension -notin @('.d','.rlib','.rmeta','.pdb','.lib','.exp','.lock')) {
        Copy-Item -LiteralPath $_.FullName -Destination $payload -Force
    }
}

function Read-PeMachine([string]$Path) {
    $stream = [IO.File]::OpenRead($Path)
    $reader = [IO.BinaryReader]::new($stream)
    try {
        if ($reader.ReadUInt16() -ne 0x5A4D) { throw "Invalid MZ header: $Path" }
        $stream.Position = 0x3C
        $stream.Position = $reader.ReadUInt32()
        if ($reader.ReadUInt32() -ne 0x4550) { throw "Invalid PE signature: $Path" }
        return $reader.ReadUInt16()
    } finally { $reader.Dispose() }
}

# Fail closed if the build accidentally omits the private Windows App SDK.
$required = @('winmozhi-app.exe','Microsoft.WindowsAppRuntime.dll','Microsoft.UI.Xaml.dll','Microsoft.Web.WebView2.Core.dll')
foreach ($name in $required) {
    $file = Join-Path $payload $name
    if (-not (Test-Path $file -PathType Leaf)) { throw "Missing required runtime file: $name" }
    $machine = Read-PeMachine $file
    if ($machine -ne $ExpectedMachine) {
        # ARM64X/ARM64EC runtime PE images may have hybrid architecture headers.
        # The Rust EXE itself must be strictly native ARM64. No x64 runtime is accepted.
        if ($name -eq 'winmozhi-app.exe' -or $ExpectedMachine -ne 0xAA64 -or $machine -notin @(0xA641,0xA64E)) {
            throw ("Wrong architecture for {0}: 0x{1:X4}" -f $file,$machine)
        }
    }
}
$version | Set-Content (Join-Path $destination 'version.txt') -Encoding ascii
Write-Host "Staged $Architecture v$version to $payload"
