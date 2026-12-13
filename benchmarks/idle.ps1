param([string]$Executable = "target/release/quarkrec.exe")
$ErrorActionPreference = "Stop"
$exe = Get-Item -LiteralPath $Executable
if (Get-Process -Name quarkrec -ErrorAction SilentlyContinue) { throw 'Close QuarkRec first' }
# The app exits after 12 seconds. This mode never starts a recording.
$watch = [Diagnostics.Stopwatch]::StartNew()
$process = Start-Process -FilePath $exe.FullName -ArgumentList '--benchmark-idle' -WindowStyle Hidden -PassThru
$ready = $null
while ($watch.ElapsedMilliseconds -lt 4000 -and !$process.HasExited) {
    $process.Refresh()
    if ($process.MainWindowHandle -ne 0) {
        $ready = $watch.ElapsedMilliseconds
        break
    }
    Start-Sleep -Milliseconds 10
}
Start-Sleep -Milliseconds 1500
$process.Refresh()
$baseCpu = $process.TotalProcessorTime.TotalMilliseconds
$start = $watch.ElapsedMilliseconds
$bytes = for ($i = 0; $i -lt 15; $i++) {
    Start-Sleep -Milliseconds 300
    $process.Refresh()
    $process.WorkingSet64
}
if ($process.HasExited) { throw 'Unexpected early exit' }
$cpu = ($process.TotalProcessorTime.TotalMilliseconds - $baseCpu) * 100 / (($watch.ElapsedMilliseconds - $start) * [Environment]::ProcessorCount)
if (!$process.WaitForExit(15000)) {throw 'Benchmark did not exit'}
[ordered]@{
    exeBytes = $exe.Length
    windowDetectedMs = $ready
    meanWorkingSetMB = [Math]::Round(($bytes | Measure-Object -Average).Average / 1000000,2)
    peakWorkingSetMB = [Math]::Round(($bytes | Measure-Object -Maximum).Maximum / 1000000,2)
    idleCpuPercent = [Math]::Round($cpu,3)
    status = $process.ExitCode
} | ConvertTo-Json
