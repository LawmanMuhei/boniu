[CmdletBinding()]
param(
    [ValidateSet('x64', 'x86')][string]$Platform = 'x64',
    [string]$OutputRoot = 'artifacts/verification',
    [switch]$SkipBuild,
    [switch]$SkipRegression,
    [ValidateRange(1, 2147483)][int]$TimeoutSeconds = 90
)
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
$root = [IO.Path]::GetFullPath($OutputRoot, $projectRoot)
if (!$root.StartsWith($projectRoot + '\', [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Test output must stay inside the project.'
}
$build = Join-Path $root "build/$Platform"
$unit = Join-Path $build 'boniu-native-tests.exe'
$window = Join-Path $build 'benchmark.exe'
if (!$SkipBuild) {
    $target = if ($Platform -eq 'x64') { 'x86_64-pc-windows-msvc' } else { 'i686-pc-windows-msvc' }
    $compiled = & cargo test --manifest-path "$projectRoot/rust/Cargo.toml" --locked --target $target --no-run --message-format=json-render-diagnostics
    if ($LASTEXITCODE) { throw "Rust test build failed for $Platform" }
    $testBinary = $compiled | ConvertFrom-Json | Where-Object {
        $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'boniu-native' -and $_.profile.test -and $_.executable
    }
    if (@($testBinary).Count -ne 1) { throw 'Expected one Rust test executable.' }
    $null = New-Item -ItemType Directory -Force -Path $build
    Copy-Item -LiteralPath $testBinary.executable -Destination $unit -Force
    $null = & "$projectRoot/rust/build.ps1" -Platform $Platform -Benchmark
    Copy-Item -LiteralPath "$projectRoot/artifacts/native/$Platform/benchmark.exe" -Destination $window -Force
}

$cases = @('unit')
if (!$SkipRegression) { $cases += 'live' }
$results = foreach ($case in $cases) {
    $live = $case -eq 'live'
    $testData = $null
    $start = [Diagnostics.ProcessStartInfo]::new($unit)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.WorkingDirectory = $build
    if ($live) {
        $testData = (New-Item -ItemType Directory -Path "$root/live-$Platform-$([guid]::NewGuid().ToString('N'))").FullName
        Copy-Item -LiteralPath "$projectRoot/rust/bench/live.html" -Destination "$testData/fixture.html"
        $start.FileName = $window
        $start.ArgumentList.Add('--window-smoke')
        $start.Environment['BONIU_BENCH_DIR'] = $testData
        $start.Environment['TEMP'] = $testData
        $start.Environment['TMP'] = $testData
    }
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $process = [Diagnostics.Process]::Start($start)
    try {
        $stdoutTask = $process.StandardOutput.ReadToEndAsync()
        $stderrTask = $process.StandardError.ReadToEndAsync()
        $events = ''
        if ($live) {
            # The local page reports each transition after verifying the player and controls.
            while (!$process.WaitForExit(50) -and $timer.Elapsed.TotalSeconds -lt $TimeoutSeconds) {
                if (!(Test-Path -LiteralPath "$testData/events.txt")) { continue }
                $events = Get-Content -LiteralPath "$testData/events.txt" -Raw -Encoding utf8
                if ($events -match 'bench:feed:true|error:') {
                    $process.Refresh()
                    if ($process.CloseMainWindow()) { break }
                }
            }
        }
        $remaining = [Math]::Max(0L, $TimeoutSeconds * 1000 - $timer.ElapsedMilliseconds)
        $timedOut = !$process.WaitForExit([int]$remaining)
        if ($timedOut) {
            $process.Kill($true)
            $process.WaitForExit()
        }
        $exitCode = if ($timedOut) { -1 } else { $process.ExitCode }
        $stdout = $stdoutTask.GetAwaiter().GetResult()
        $stderr = $stderrTask.GetAwaiter().GetResult()
        if ($live) {
            if (Test-Path -LiteralPath "$testData/events.txt") { $events = Get-Content -LiteralPath "$testData/events.txt" -Raw -Encoding utf8 }
            $stdout += $events
            if ($events -match 'error:' -or $events -notmatch '(?s)bench:live:true.*bench:feed:true') {
                $stderr += 'Live layout and portrait restoration did not both succeed.'
                if ($exitCode -eq 0) { $exitCode = 1 }
            }
        }
        Write-Host "$case exit=$exitCode elapsed=$($timer.ElapsedMilliseconds)ms"
        if ($stdout) { Write-Host $stdout.Trim() }
        if ($stderr) { Write-Host $stderr.Trim() }
        [ordered]@{
            case = $case
            platform = $Platform
            exitCode = $exitCode
            timedOut = $timedOut
            elapsedMs = $timer.ElapsedMilliseconds
            stdout = $stdout
            stderr = $stderr
            dataDirectory = $testData
        }
    } finally {
        if (!$process.HasExited) { $process.Kill($true) }
        $process.Dispose()
    }
}
$reportPath = Join-Path $root "tests-$Platform.json"
ConvertTo-Json -InputObject @($results) -Depth 8 | Set-Content -LiteralPath $reportPath -Encoding utf8NoBOM
Write-Host "REPORT=$reportPath"
if (@($results | Where-Object { $_.exitCode -ne 0 }).Count) { throw "Rust tests failed for $Platform" }
