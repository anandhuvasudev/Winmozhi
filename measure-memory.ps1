# Run against a release build, first while idle and then during normal typing.
# This measures the whole process, including Windows Runtime and framework memory.
param(
    [string]$ProcessName = 'winmozhi-app',
    [int]$ProcessId = 0,
    [ValidateRange(5,600)][int]$Seconds = 30,
    [ValidateRange(1,10)][int]$IntervalSeconds = 1,
    [ValidateRange(0,10000)][int]$IntervalMilliseconds = 0,
    [string]$Stage = "unspecified",
    [string]$CsvPath,
    [string]$ModulesCsvPath,
    [string]$PeakModulesCsvPath,
    [string]$BaselineModulesCsvPath,
    [string]$ExitDiagnosticsPath
)
# Oldest by actual start time, not PID: the Store helper can share the EXE name.
$proc = if ($ProcessId -gt 0) {
    Get-Process -Id $ProcessId -ErrorAction Stop
} else {
    Get-Process -Name $ProcessName -ErrorAction Stop |
        Sort-Object StartTime | Select-Object -First 1
}
$originalStart = $proc.StartTime
# Cache an open handle so an exited process can still report its exit code.
try { $null = $proc.Handle } catch { Write-Warning "Exit code may be unavailable: $_" }
$exeName = [IO.Path]::GetFileName($proc.Path)
$endedEarly = $false
$endReason = "Requested duration completed"
$lastModules = $null
if ($IntervalMilliseconds -eq 0) { $IntervalMilliseconds = $IntervalSeconds * 1000 }
Write-Host "Executable: $($proc.Path)"
Write-Host "Started: $originalStart"

$idToMeasure = $proc.Id
$samples = @()
$clock = [Diagnostics.Stopwatch]::StartNew()
$lastCpu = $null
$lastTime = $null
$peakCapturedMiB = 0
$logicalCores = [Environment]::ProcessorCount
while ($clock.Elapsed.TotalSeconds -lt $Seconds) {
    $p = Get-Process -Id $idToMeasure -ErrorAction SilentlyContinue
    if (-not $p) { $endedEarly = $true; $endReason = "Process disappeared"; break }
    try {
    if ($p.StartTime -ne $originalStart) { $endedEarly = $true; $endReason = "PID reused"; break }
    $elapsed = $clock.Elapsed.TotalSeconds
    $cpu = $p.TotalProcessorTime.TotalSeconds
    $corePct = $null
    $totalPct = $null
    if ($null -ne $lastCpu -and $elapsed -gt $lastTime) {
        $corePct = [math]::Round(100 * [math]::Max(0, $cpu - $lastCpu) / ($elapsed - $lastTime), 2)
        $totalPct = [math]::Round($corePct / $logicalCores, 2)
    }
    $lastCpu = $cpu
    $lastTime = $elapsed
    $private = [math]::Round($p.PrivateMemorySize64 / 1MB, 2)
    $samples += [pscustomobject]@{
        Time = (Get-Date).ToString('o')
        CpuOneCorePct = $corePct
        CpuTotalPct = $totalPct
        WorkingSetMiB = [math]::Round($p.WorkingSet64 / 1MB, 2)
        PrivateMiB = [math]::Round($p.PrivateMemorySize64 / 1MB, 2)
        Handles = $p.HandleCount
        Threads = $p.Threads.Count
    }
    if (($PeakModulesCsvPath -or $BaselineModulesCsvPath -or $ModulesCsvPath) -and ($private -ge ($peakCapturedMiB + 12))) {
        try {
            $lastModules = @($p.Modules | Select-Object ModuleName, FileName,
                @{Name='ImageMiB';Expression={[math]::Round($_.ModuleMemorySize / 1MB, 2)}} |
                Sort-Object ModuleName)
            if ($BaselineModulesCsvPath -and $peakCapturedMiB -eq 0) {
                $lastModules | Export-Csv -Path $BaselineModulesCsvPath -NoTypeInformation
            }
            if ($PeakModulesCsvPath) { $lastModules | Export-Csv -Path $PeakModulesCsvPath -NoTypeInformation }
            $peakCapturedMiB = $private
        } catch { Write-Warning "Peak module inventory unavailable: $_" }
    }
    } catch { $endedEarly = $true; $endReason = "Sampling failed: $_"; break }
    finally { $p.Dispose() }
    Start-Sleep -Milliseconds $IntervalMilliseconds
}
$exitCode = $null
try {
    if ($proc.HasExited) {
        $exitCode = $proc.ExitCode
        $endedEarly = $endedEarly -or ($clock.Elapsed.TotalSeconds -lt $Seconds)
    }
} catch { Write-Warning "Exit status unavailable: $_" }
if ($endedEarly) {
    Write-Warning ("Incomplete benchmark: {0}; elapsed {1:N1}s of {2}s" -f $endReason, $clock.Elapsed.TotalSeconds, $Seconds)
    if ($null -ne $exitCode) { Write-Warning ("Process exit code: {0} (0x{0:X8})" -f $exitCode) }
}
if ($ExitDiagnosticsPath) {
    $events = @()
    if ($endedEarly) {
        try {
            $events = @(Get-WinEvent -FilterHashtable @{LogName='Application'; Id=1000,1001,1002; StartTime=$originalStart.AddSeconds(-2)} -ErrorAction Stop |
                Where-Object { $_.Message -like "*$exeName*" } |
                Select-Object -First 10 TimeCreated, Id, ProviderName, Message)
        } catch { Write-Warning "No matching Windows application crash events available yet: $_" }
    }
    [pscustomobject]@{ PID=$idToMeasure; Started=$originalStart; RequestedSeconds=$Seconds;
        ElapsedSeconds=[math]::Round($clock.Elapsed.TotalSeconds,2); Samples=$samples.Count;
        EndedEarly=$endedEarly; EndReason=$endReason; ExitCode=$exitCode; ApplicationEvents=$events } |
        ConvertTo-Json -Depth 6 | Set-Content -Path $ExitDiagnosticsPath -Encoding UTF8
}
if ($samples.Count -eq 0) { throw 'No samples collected.' }
function Summarize($column) {
    $values = @($samples | ForEach-Object { $_.$column } | Where-Object { $null -ne $_ } | Sort-Object)
    if ($values.Count -eq 0) { return }
    $low = [int][math]::Floor(($values.Count - 1) / 2)
    $high = [int][math]::Ceiling(($values.Count - 1) / 2)
    $p95 = [int][math]::Ceiling($values.Count * .95) - 1
    [pscustomobject]@{
        Metric = $column
        Minimum = $values[0]
        Median = [math]::Round(($values[$low] + $values[$high]) / 2, 2)
        P95 = $values[$p95]
        Maximum = $values[-1]
    }
}
Write-Host "Measured PID $idToMeasure ($($samples.Count) samples; stage: $Stage)"
if ($CsvPath) {
    $samples | Select-Object @{Name='Stage';Expression={$Stage}}, * | Export-Csv -Path $CsvPath -NoTypeInformation
}
@('WorkingSetMiB','PrivateMiB','Handles','Threads','CpuOneCorePct','CpuTotalPct') | ForEach-Object { Summarize $_ } | Format-Table -AutoSize

# Optional diagnostic only: module image sizes are not physical/private RAM.
if ($ModulesCsvPath) {
    $p = Get-Process -Id $idToMeasure -ErrorAction SilentlyContinue
    if ($p -and $p.StartTime -eq $originalStart) {
        try {
            $p.Modules | Select-Object ModuleName, FileName,
                @{Name='ImageMiB';Expression={[math]::Round($_.ModuleMemorySize / 1MB, 2)}} |
                Sort-Object ModuleName | Export-Csv -Path $ModulesCsvPath -NoTypeInformation
        } catch {
            Write-Warning "Module inventory unavailable: $_"
        }
    } elseif ($lastModules) {
        Write-Warning "Process exited: final module CSV contains last captured peak, not a live final inventory."
        $lastModules | Export-Csv -Path $ModulesCsvPath -NoTypeInformation
    }
    if ($p) { $p.Dispose() }
}
$proc.Dispose()
