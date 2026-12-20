# Build and verify both native release EXEs. Does not package, sign or publish.
# Run from a Visual Studio Developer PowerShell with x64 and ARM64 C++ tools/SDK.
param([switch]$SkipTests, [string]$ReportPath = 'release-build-report.json')
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

function Invoke-Checked([string]$Exe, [string[]]$Arguments) {
    & $Exe @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Exe failed with exit $LASTEXITCODE" }
}

function Get-PeMachine([string]$Path) {
    $stream = [IO.File]::OpenRead($Path)
    try {
        $reader = New-Object IO.BinaryReader($stream)
        if ($reader.ReadUInt16() -ne 0x5A4D) { throw "Not an MZ executable: $Path" }
        $stream.Position = 0x3C
        $stream.Position = $reader.ReadInt32()
        if ($reader.ReadUInt32() -ne 0x4550) { throw "Invalid PE signature: $Path" }
        $reader.ReadUInt16()
    } finally { $stream.Dispose() }
}

if (-not (Test-Path Cargo.lock)) { throw 'Cargo.lock is required for reproducible release builds.' }
if (Get-Process -Name 'winmozhi-app' -ErrorAction SilentlyContinue) {
    throw 'Quit WinMozhi before building and running release tests.'
}
$targets = @(
    @{ Triple='x86_64-pc-windows-msvc'; Machine=0x8664; Arch='x64'; Installer='WinMozhi_Installer_win-x64.exe' },
    @{ Triple='aarch64-pc-windows-msvc'; Machine=0xAA64; Arch='arm64'; Installer='WinMozhi_Installer_win-arm64.exe' }
)
Invoke-Checked 'rustup' @('target','add','x86_64-pc-windows-msvc','aarch64-pc-windows-msvc')
if (-not $SkipTests) {
    Invoke-Checked 'cargo' @('test','--locked','--workspace','--release')
} else { Write-Warning 'Tests were skipped. Do not treat this as a release sign-off.' }

$metadata = & cargo metadata --locked --no-deps --format-version 1
if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed' }
$meta = $metadata | ConvertFrom-Json
$version = ($meta.packages | Where-Object name -eq 'winmozhi-app').version
$results = foreach ($target in $targets) {
    Invoke-Checked 'cargo' @('build','--locked','--release','-p','winmozhi-app','--target',$target.Triple) | Out-Host
    $directory = Join-Path $meta.target_directory "$($target.Triple)\release"
    $exe = Join-Path $directory 'winmozhi-app.exe'
    if (-not (Test-Path $exe)) { throw "Missing $exe" }
    $machine = Get-PeMachine $exe
    if ($machine -ne $target.Machine) { throw "Incorrect PE machine type for $exe : $machine" }
    [pscustomobject]@{
        Architecture=$target.Arch; RustTarget=$target.Triple; Version=$version;
        Executable=$exe; RuntimeDirectory=$directory;
        Machine=('0x{0:X4}' -f $machine); SHA256=(Get-FileHash $exe -Algorithm SHA256).Hash;
        WebsiteInstallerName=$target.Installer
    }
}
$results | ConvertTo-Json -Depth 4 | Set-Content -Path $ReportPath -Encoding UTF8
$results | Format-List
Write-Host "Native builds verified. Next: run hardware smoke tests and existing MSIX/Inno Setup packaging scripts using the architecture-specific runtime payloads."
