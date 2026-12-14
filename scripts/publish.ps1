[CmdletBinding(SupportsShouldProcess = $true)]
param(
    [Parameter(Mandatory = $true)]
    [ValidatePattern('^\d+\.\d+\.\d+$')]
    [string]$Version,
    [string]$Notes = '稳定性改进和问题修复。',
    [switch]$RequireSigning
)

$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
$packageVersion = & (Join-Path $PSScriptRoot 'check-version.ps1')
if ($packageVersion -ne $Version) {
    throw "Requested v$Version, but rust/Cargo.toml specifies v$packageVersion."
}

# -WhatIf builds the real distribution locally and skips the GitHub upload.
$uploadWhatIf = $WhatIfPreference
$WhatIfPreference = $false
try {
    # Manual downloads and existing update clients use the same two executable names.
    $releaseFiles = foreach ($platform in 'x64', 'x86') {
        $build = & (Join-Path $PSScriptRoot 'build.ps1') -Platform $platform -RequireSigning:$RequireSigning
        $name = if ($platform -eq 'x64') { 'BoniuMoyu.exe' } else { 'BoniuMoyu-x86.exe' }
        $executable = Join-Path $projectRoot "dist/$name"
        Copy-Item -LiteralPath $build.FullName -Destination $executable -Force
        $hash = (Get-FileHash -LiteralPath $executable -Algorithm SHA256).Hash.ToLowerInvariant()
        [IO.File]::WriteAllText("$executable.sha256", "$hash  $name`n", [Text.UTF8Encoding]::new($false))
        $executable
        "$executable.sha256"
    }
} finally {
    $WhatIfPreference = $uploadWhatIf
}

$releaseTarget = "GitHub release v$Version (LawmanMuhei/boniu)"
if (-not $PSCmdlet.ShouldProcess($releaseTarget, "Upload $($releaseFiles.Count) assets")) {
    foreach ($file in $releaseFiles) {
        $item = Get-Item -LiteralPath $file
        $digest = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant()
        Write-Host ("{0,-26} {1,10} bytes  sha256 {2}" -f $item.Name, $item.Length, $digest)
    }
    return
}

$gh = Get-Command gh.exe -ErrorAction SilentlyContinue
if (-not $gh) { throw 'GitHub CLI (gh.exe) was not found. Install it and run gh auth login first.' }
& $gh.Source release create "v$Version" @releaseFiles --repo 'LawmanMuhei/boniu' --title "波妞摸鱼 v$Version" --notes $Notes
if ($LASTEXITCODE -ne 0) { throw "GitHub release failed with exit code $LASTEXITCODE." }
Write-Host "Published v$Version for x64 and x86 with SHA-256 checksums."
