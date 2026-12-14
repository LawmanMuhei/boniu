param(
    [Parameter(Mandatory)][string]$Video,
    [ValidateSet('x64', 'x86')][string]$Platform = 'x64',
    [ValidateRange(0, 3600)][int]$PlaybackSeconds = 0,
    [ValidateRange(1, 100)][int]$Iterations = 20
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath "$PSScriptRoot/../../artifacts/native").Path
$run = New-Item -ItemType Directory -Path "$root/run-$Platform-$([guid]::NewGuid().ToString('N'))"
$file = Get-Item -LiteralPath $Video
if ($file.Length -gt 786432) { throw 'Use a shorter MP4 to stay within the WebView2 NavigateToString limit.' }
$clip = [IO.File]::ReadAllBytes($file.FullName)
$videoHash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($clip))
$template = Get-Content -LiteralPath "$PSScriptRoot/fixture.html" -Encoding utf8 -Raw
$html = $template.Replace('VIDEO_BASE64', [Convert]::ToBase64String($clip))
if ($html.Length -gt 1048575) { throw 'Use a shorter MP4 to stay within the WebView2 NavigateToString limit.' }
Write-Host "Report folder $run"

if (-not ('BenchWindow' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class BenchWindow {
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll")] public static extern int GetWindowThreadProcessId(IntPtr hwnd, out int id);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int w, int h, uint flags);
    [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeoutW(IntPtr hwnd, uint msg, IntPtr wp, IntPtr lp, uint flags, uint ms, out IntPtr result);
}
'@
}

function Get-Events($App) {
    if (Test-Path -LiteralPath $App.Events) {
        $stream = [IO.File]::Open($App.Events, 'Open', 'Read', 'ReadWrite')
        $reader = [IO.StreamReader]::new($stream, [Text.Encoding]::UTF8)
        try { $text = $reader.ReadToEnd() } finally { $reader.Dispose() }
        # Ignore the last line until the host finishes writing it.
        $lines = $text.Substring(0, $text.LastIndexOf("`n") + 1).Split("`n", [StringSplitOptions]::RemoveEmptyEntries)
        $failure = $lines | Where-Object { $_ -match ' (bench:)?error:' } | Select-Object -First 1
        if ($failure) { throw "$($App.Name) $failure" }
        $lines
    }
}

function Wait-EventLine($App, [string]$Pattern, [long]$Since = 0, [int]$TimeoutMs = 15000) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    do {
        $lines = @(Get-Events $App)
        for ($index = $lines.Count - 1; $index -ge 0; $index--) {
            $line = $lines[$index]
            if ($line -match "^(\d+) $Pattern" -and [long]$Matches[1] -ge $Since) { return $line }
        }
        if ($App.Process.HasExited) { throw "$($App.Name) exited with $($App.Process.ExitCode)" }
        Start-Sleep -Milliseconds 20
    } while ($watch.ElapsedMilliseconds -lt $TimeoutMs)
    throw "$($App.Name) timeout waiting for $Pattern"
}

function Get-Micros {
    [long](([DateTime]::UtcNow.Ticks - [DateTime]::UnixEpoch.Ticks) / 10)
}

function Send-WindowCommand($App, [int]$Id) {
    $owner = 0
    $null = [BenchWindow]::GetWindowThreadProcessId($App.Hwnd, [ref]$owner)
    if ($owner -ne $App.Process.Id -or $App.Process.HasExited) { throw 'Benchmark window no longer owned by test process' }
    $msg = if ($Id -eq 0) { 0x0010 } else { 0x0312 }
    $result = [IntPtr]::Zero
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $ok = [BenchWindow]::SendMessageTimeoutW($App.Hwnd, $msg, $Id, 0, 2, 3000, [ref]$result)
    $timer.Stop()
    if ($ok -eq 0) { throw "$($App.Name) window command failed" }
    $timer.Elapsed.TotalMilliseconds
}

function Get-Sample($App) {
    $children = Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" -Property ProcessId,ParentProcessId
    $ids = [Collections.Generic.HashSet[int]]::new()
    $null = $ids.Add($App.Process.Id)
    do {
        $count = $ids.Count
        foreach ($child in $children) {
            if ($ids.Contains($child.ParentProcessId)) { $null = $ids.Add($child.ProcessId) }
        }
    } while ($ids.Count -gt $count)
    $processes = @{}
    foreach ($id in $ids) {
        $process = Get-Process -Id $id -ErrorAction SilentlyContinue
        if ($process) {
            $processes[$id] = @{ Cpu = $process.TotalProcessorTime.TotalMilliseconds; Memory = $process.PrivateMemorySize64 }
        }
    }
    if (!$processes.ContainsKey($App.Process.Id) -or $processes.Count -lt 2) { throw 'Missing host or WebView2 processes' }
    $gpu = @{}
    foreach ($counter in (Get-CimInstance Win32_PerfRawData_GPUPerformanceCounters_GPUEngine -ErrorAction SilentlyContinue)) {
        if ($counter.Name -match '^pid_(\d+)_(.+)$' -and $ids.Contains([int]$Matches[1])) {
            $gpu[$counter.Name] = [long]$counter.RunningTime
        }
    }
    $quality = Get-Events $App | Where-Object { $_ -match ' bench:quality:' } | Select-Object -Last 1
    $parts = $quality.Split(':')
    [pscustomobject]@{
        Time = Get-Micros
        Processes = $processes
        Gpu = $gpu
        Frames = [long]$parts[2]
        Dropped = [long]$parts[3]
    }
}

function Get-Delta($App, $Before, $After) {
    $elapsed = ($After.Time - $Before.Time) / 1000.0
    $cpu = 0.0
    $memory = 0L
    foreach ($id in $After.Processes.Keys) {
        $memory += $After.Processes[$id].Memory
        if ($Before.Processes.ContainsKey($id)) { $cpu += $After.Processes[$id].Cpu - $Before.Processes[$id].Cpu }
    }
    $engines = @{}
    foreach ($key in $After.Gpu.Keys) {
        if ($Before.Gpu.ContainsKey($key)) {
            $engine = $key -replace '^pid_\d+_', ''
            $engines[$engine] += ($After.Gpu[$key] - $Before.Gpu[$key]) / (100 * $elapsed)
        }
    }
    $hostId = $App.Process.Id
    $cores = [Environment]::ProcessorCount
    $hostCpu = $After.Processes[$hostId].Cpu - $Before.Processes[$hostId].Cpu
    [ordered]@{
        elapsedSec = [Math]::Round($elapsed / 1000, 2)
        processes = $After.Processes.Count
        hostMiB = [Math]::Round($After.Processes[$hostId].Memory / 1MB, 2)
        groupMiB = [Math]::Round($memory / 1MB, 2)
        hostCpuPct = [Math]::Round(100 * $hostCpu / $elapsed / $cores, 4)
        groupCpuPct = [Math]::Round(100 * $cpu / $elapsed / $cores, 4)
        busiestGpuEnginePct = if ($engines.Count) { [Math]::Round(($engines.Values | Measure-Object -Maximum).Maximum, 3) }
        totalVideoFrames = $After.Frames
        droppedVideoFrames = $After.Dropped
        droppedPct = [Math]::Round(100 * $After.Dropped / $After.Frames, 4)
    }
}

function Measure-Toggles($App) {
    $null = Send-WindowCommand $App 3
    $null = Send-WindowCommand $App 3
    $at = Get-Micros
    $null = Send-WindowCommand $App 4
    $null = Wait-EventLine $App 'bench:clean:true' $at
    $at = Get-Micros
    $null = Send-WindowCommand $App 4
    $null = Wait-EventLine $App 'bench:clean:false' $at
    $hide = @()
    $restore = @()
    for ($index = 0; $index -le $Iterations; $index++) {
        $at = Get-Micros
        $dispatch = Send-WindowCommand $App 1
        if ([BenchWindow]::IsWindowVisible($App.Hwnd)) { throw 'Window still visible' }
        $null = Wait-EventLine $App 'bench:paused' $at
        if ($index -eq $Iterations) {
            $null = Wait-EventLine $App 'suspended' $at 23000
            $before = Get-Sample $App
            Start-Sleep -Milliseconds 2500
            $App.Report.suspended = Get-Delta $App $before (Get-Sample $App)
        } else {
            Start-Sleep -Milliseconds 150
        }
        $at = Get-Micros
        $null = Send-WindowCommand $App 1
        if (![BenchWindow]::IsWindowVisible($App.Hwnd)) { throw 'Window did not restore' }
        $line = Wait-EventLine $App 'bench:frame:' $at
        $latency = [double]$line.Split(':')[2] - ($at / 1000.0)
        if ($latency -lt 0) { throw 'Stale frame timestamp' }
        if ($index -eq $Iterations) {
            $App.Report.afterSuspendFrameMs = [Math]::Round($latency, 2)
        } else {
            $hide += [Math]::Round($dispatch, 2)
            $restore += [Math]::Round($latency, 2)
        }
        Start-Sleep -Milliseconds 160
    }
    $p95 = [Math]::Ceiling($Iterations * 0.95) - 1
    $App.Report.hideDispatchMs = $hide
    $App.Report.restoreFrameMs = $restore
    $App.Report.hideP95Ms = @($hide | Sort-Object)[$p95]
    $App.Report.restoreP95Ms = @($restore | Sort-Object)[$p95]
}

$apps = [Collections.Generic.List[object]]::new()
try {
    foreach ($name in 'Rust', 'CSharp') {
        $dir = New-Item -ItemType Directory -Path "$run/$name"
        [IO.File]::WriteAllText("$dir/fixture.html", $html, [Text.UTF8Encoding]::new($false))
        $start = @{
            FilePath = "$root/$Platform/benchmark.exe"
            Environment = @{ BONIU_BENCH_DIR = $dir.FullName; TEMP = $dir.FullName; TMP = $dir.FullName }
            WindowStyle = 'Hidden'
            PassThru = $true
        }
        if ($name -eq 'CSharp') {
            $start.FilePath = "$root/baseline/build/$Platform/Baseline.exe"
            $start.ArgumentList = '--regression-test'
        }
        $process = Start-Process @start
        $app = [pscustomobject]@{
            Name = $name; Process = $process; Events = "$dir/events.txt"; Hwnd = [IntPtr]::Zero
            Report = [ordered]@{ name = $name; platform = $Platform; videoSha256 = $videoHash }
        }
        $apps.Add($app)
        $startMs = ($process.StartTime.ToUniversalTime().Ticks - [DateTime]::UnixEpoch.Ticks) / 10000.0
        $window = Wait-EventLine $app 'window:'
        $app.Hwnd = [IntPtr][long]$window.Split(':')[1]
        $app.Report.windowMs = [Math]::Round([long]$window.Split(' ')[0] / 1000 - $startMs, 2)
        $center = [int]([BenchWindow]::GetSystemMetrics(0) / 2)
        $left = if ($name -eq 'CSharp') { [Math]::Max(0, $center - 435) } else { $center + 15 }
        $null = [BenchWindow]::SetWindowPos($app.Hwnd, 0, $left, 16, 0, 0, 0x15)
        if (![BenchWindow]::IsWindowVisible($app.Hwnd)) { throw "$name is hidden" }
        $frame = Wait-EventLine $app 'bench:frame:'
        $app.Report.firstFrameMs = [Math]::Round([double]$frame.Split(':')[2] - $startMs, 2)
        $app.Report.videoSize = $frame.Split(':')[3]
        $app.Report.runtime = (Wait-EventLine $app 'bench:runtime:').Split(':', 3)[2]
        $app.Report.viewport = (Wait-EventLine $app 'bench:quality:').Split(':')[-1]
        Write-Host "$name ready, first frame $($app.Report.firstFrameMs) ms"
    }
    foreach ($field in 'runtime', 'videoSize', 'viewport') {
        if ($apps[0].Report[$field] -ne $apps[1].Report[$field]) { throw "Mismatched $field" }
    }
    $initial = @{}
    foreach ($app in $apps) { $initial[$app.Name] = Get-Sample $app }
    $duration = [Diagnostics.Stopwatch]::StartNew()
    do {
        Start-Sleep -Seconds 6
        foreach ($app in $apps) {
            $sample = Get-Sample $app
            if ($app.Report.latest -and $sample.Frames -le $app.Report.latest.totalVideoFrames) {
                throw "$($app.Name) stopped submitting video frames during playback"
            }
            $delta = Get-Delta $app $initial[$app.Name] $sample
            if (!$app.Report.playing) { $app.Report.playing = $delta }
            $app.Report.latest = $delta
        }
        $apps.Report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath "$run/report.json" -Encoding utf8NoBOM
        if ($PlaybackSeconds -le $duration.Elapsed.TotalSeconds) { break }
        $remaining = [Math]::Max(0, $PlaybackSeconds - $duration.Elapsed.TotalSeconds - 6)
        Start-Sleep -Seconds ([Math]::Min(52, $remaining))
    } while ($true)
    foreach ($app in $apps) {
        Measure-Toggles $app
        $apps.Report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath "$run/report.json" -Encoding utf8NoBOM
        Write-Host "$($app.Name) hide P95 $($app.Report.hideP95Ms) ms, frame P95 $($app.Report.restoreP95Ms) ms"
    }
} finally {
    foreach ($app in $apps) {
        if (!$app.Process.HasExited) {
            try { $null = Send-WindowCommand $app 0 } catch { Write-Warning $_ }
            if (!$app.Process.WaitForExit(4000)) { $app.Process.Kill($true) }
        }
        $app.Process.Dispose()
    }
}
