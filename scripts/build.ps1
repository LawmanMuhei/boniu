[CmdletBinding()]
param(
    [string]$Configuration = 'Release',
    [string]$OutputRoot = '',
    [switch]$TestsOnly,
    [switch]$SkipSigning,
    [switch]$RequireSigning,
    [ValidateSet('x64', 'x86')]
    [string]$Platform = 'x64',
    [string]$SignPfxPath = $env:BONIU_SIGN_PFX,
    [string]$SignPfxPassword = $env:BONIU_SIGN_PASSWORD,
    [string]$SignCertificateThumbprint = $env:BONIU_SIGN_THUMBPRINT
)

$ErrorActionPreference = 'Stop'
if ($RequireSigning -and ($SkipSigning -or $TestsOnly)) { throw 'RequireSigning conflicts with validation/no-signing mode.' }
if ($RequireSigning -and [string]::IsNullOrWhiteSpace($SignPfxPath) -and [string]::IsNullOrWhiteSpace($SignCertificateThumbprint)) {
    throw 'RequireSigning needs BONIU_SIGN_PFX or BONIU_SIGN_THUMBPRINT. No certificate was configured.'
}
$projectRoot = Split-Path -Parent $PSScriptRoot

function Invoke-CodeSign([string]$FilePath) {
    if ($SkipSigning -or $TestsOnly) { Write-Host "Code signing disabled for validation: $FilePath"; return }
    if ([string]::IsNullOrWhiteSpace($SignPfxPath) -and [string]::IsNullOrWhiteSpace($SignCertificateThumbprint)) {
        Write-Host "Code signing skipped (no certificate configured): $FilePath"
        return
    }
    $signTool = Get-Command signtool.exe -ErrorAction SilentlyContinue
    if (-not $signTool) {
        $candidate = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin" -Filter signtool.exe -Recurse -ErrorAction SilentlyContinue |
            Where-Object { $_.FullName -match '\\x64\\signtool\.exe$' } | Sort-Object FullName -Descending | Select-Object -First 1
        if (-not $candidate) { throw 'signtool.exe was not found. Install the Windows SDK signing tools.' }
        $signTool = $candidate.FullName
    } else { $signTool = $signTool.Source }
    $signArguments = @('sign', '/fd', 'SHA256', '/td', 'SHA256', '/tr', 'http://timestamp.digicert.com')
    if (-not [string]::IsNullOrWhiteSpace($SignPfxPath)) {
        $signArguments += @('/f', $SignPfxPath)
        if (-not [string]::IsNullOrEmpty($SignPfxPassword)) { $signArguments += @('/p', $SignPfxPassword) }
    } else {
        $signArguments += @('/sha1', $SignCertificateThumbprint)
    }
    $signArguments += $FilePath
    & $signTool @signArguments
    if ($LASTEXITCODE -ne 0) { throw "Code signing failed with exit code ${LASTEXITCODE}: $FilePath" }
    $signature = Get-AuthenticodeSignature -LiteralPath $FilePath
    if ($signature.Status -ne 'Valid') { throw "Signature verification failed: $($signature.Status)" }
}

$version = & (Join-Path $PSScriptRoot 'check-version.ps1')
$outputBase = [IO.Path]::GetFullPath($OutputRoot, $projectRoot)
if ($outputBase -ne $projectRoot -and !$outputBase.StartsWith($projectRoot + '\', [StringComparison]::OrdinalIgnoreCase)) {
    throw 'OutputRoot must stay inside the project.'
}

if ($TestsOnly) {
    $testRoot = if ($outputBase -eq $projectRoot) { Join-Path $projectRoot 'artifacts/verification' } else { $outputBase }
    & (Join-Path $PSScriptRoot 'test.ps1') -Platform $Platform -OutputRoot $testRoot -SkipRegression
    Write-Host "TEST_EXECUTABLE=$testRoot\build\$Platform\boniu-native-tests.exe"
    return
}

$native = & (Join-Path $projectRoot 'rust/build.ps1') -Platform $Platform
$info = [Diagnostics.FileVersionInfo]::GetVersionInfo($native.FullName)
if ($info.FileVersion -ne "$version.0" -or $info.ProductName -ne 'Boniu Native') {
    throw "Expected Boniu Native v$version for $Platform."
}
$dist = New-Item -ItemType Directory -Force -Path (Join-Path $outputBase 'dist')
$fileName = if ($Platform -eq 'x86') { '波妞摸鱼-x86.exe' } else { '波妞摸鱼.exe' }
$destination = Join-Path $dist.FullName $fileName
$staged = Join-Path $dist.FullName ("$fileName.$([guid]::NewGuid().ToString('N')).exe")
try {
    Copy-Item -LiteralPath $native.FullName -Destination $staged
    Invoke-CodeSign $staged
    [IO.File]::Move($staged, $destination, $true)
} finally {
    if (Test-Path -LiteralPath $staged) { Remove-Item -LiteralPath $staged }
}
Get-Item -LiteralPath $destination | Select-Object FullName, Length, LastWriteTime
