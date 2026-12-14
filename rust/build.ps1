param(
    [ValidateSet('x64', 'x86')][string]$Platform = 'x64',
    [switch]$Benchmark
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath "$PSScriptRoot/..").Path
$target = if ($Platform -eq 'x64') { 'x86_64-pc-windows-msvc' } else { 'i686-pc-windows-msvc' }
$out = New-Item -ItemType Directory -Force -Path "$root/artifacts/native/$Platform"
$cargoArgs = @('--manifest-path', "$root/rust/Cargo.toml", '--locked', '--release', '--target', $target)
$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$root/rust/target" }
foreach ($variant in 'boniu-native', 'benchmark') {
    if ($variant -eq 'benchmark' -and !$Benchmark) { break }
    $features = if ($variant -eq 'benchmark') { @('--features', 'benchmark') } else { @() }
    & cargo rustc @cargoArgs @features -- -C target-feature=+crt-static -C link-arg=/DEBUG:NONE
    if ($LASTEXITCODE) { throw "Cargo build failed for $variant" }
    Copy-Item -LiteralPath "$targetDir/$target/release/boniu-native.exe" -Destination "$out/$variant.exe" -Force
}
Get-Item -LiteralPath "$out/boniu-native.exe" | Select-Object FullName,Length
