# Run after copying the changed Rust source files into your existing repository.
$legacy = Join-Path $PSScriptRoot 'crates/winmozhi-core/src/telemetry.rs'
if (Test-Path -LiteralPath $legacy -PathType Leaf) {
    Remove-Item -LiteralPath $legacy -ErrorAction Stop
    Write-Host 'Removed retired desktop telemetry module.'
} else {
    Write-Host 'Retired desktop telemetry module is already absent.'
}
