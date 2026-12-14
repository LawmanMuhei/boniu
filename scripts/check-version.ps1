[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $root 'rust/Cargo.toml'
$metadata = & cargo metadata --manifest-path $manifest --format-version 1 --locked --no-deps
if ($LASTEXITCODE -ne 0) { throw 'Could not read Rust package metadata.' }
$package = ($metadata | ConvertFrom-Json).packages | Where-Object { $_.name -eq 'boniu-native' }
$version = $package.version
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw 'Expected a three-part version in rust/Cargo.toml.' }
$readme = Get-Content -LiteralPath (Join-Path $root 'README.md') -Raw -Encoding utf8
$guide = Get-Content -LiteralPath (Join-Path $root '波妞摸鱼-使用说明.txt') -Raw -Encoding utf8
if (!$readme.Contains("-Version $version ")) { throw 'README release example is out of date.' }
if (!$guide.Contains("波妞摸鱼 $version ") -or !$guide.Contains('x86')) { throw 'User guide version or architecture is out of date.' }
$version
