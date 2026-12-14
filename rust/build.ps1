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
if (!$Benchmark) { return }

# Reuse the project's compiler, SDK checks, manifest, source list and release flags.
& {
    . "$root/scripts/build.ps1" -OutputRoot 'artifacts/native/baseline' -SkipSigning -Platform $Platform
    $sources = @($appSources | Where-Object { [IO.Path]::GetFileName($_) -ne 'MainForm.Regression.cs' })
    $sources += (Resolve-Path -LiteralPath "$projectRoot/rust/bench/Baseline.cs").Path
    & $compiler /nologo /codepage:65001 /optimize+ /debug- "/platform:$Platform" /target:winexe `
        "/win32manifest:$manifestPath" "/out:$buildRoot/Baseline.exe" $referenceArguments $sources
    if ($LASTEXITCODE) { throw 'C# benchmark compilation failed' }
    Copy-Item -LiteralPath "$projectRoot/app.config" -Destination "$buildRoot/Baseline.exe.config" -Force
}
