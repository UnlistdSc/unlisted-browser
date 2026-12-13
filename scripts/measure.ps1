# Process-tree memory/CPU measurement (methodology: docs/PERFORMANCE.md).
#
# Attach mode (default): measures every running process with the image name.
#   scripts/measure.ps1 [-Name Unlisted] [-Samples 5] [-Interval 2] [-IdleSeconds 0]
#
# Launch mode (redesign phase 5): starts the given build on a fresh profile on the secondary
# monitor, lets it settle, measures only the tree it started (an installed VEIL is not counted),
# closes it, and repeats for each UI and run. Prints one row per run and the range per UI.
#   scripts/measure.ps1 -Exe dist\release\Unlisted.exe [-Url https://example.com/] [-Ui renaissance,classic]
#                       [-Runs 3] [-Settle 30] [-IdleSeconds 60]
#
# Sums private bytes and private working set over the tree; reports the median of N samples,
# plus CPU % of one core over -IdleSeconds if > 0.
param(
  [string]$Name = 'Unlisted', [int]$Samples = 5, [int]$Interval = 2, [int]$IdleSeconds = 0,
  [string]$Exe, [string]$Url = 'https://example.com/', [string[]]$Ui = @('renaissance', 'classic'),
  [int]$Runs = 3, [int]$Settle = 30, [int]$Width = 1280, [int]$Height = 820
)
$ErrorActionPreference = 'Stop'

# Ids of $Root and all its descendants (or of every process named $Name when $Root is 0).
function Get-TreeIds([int]$Root) {
  if ($Root -eq 0) { return (Get-Process -Name $Name -ErrorAction SilentlyContinue).Id }
  $all = Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId
  $ids = @($Root); $grew = $true
  while ($grew) {
    $more = $all | Where-Object { $ids -contains [int]$_.ParentProcessId -and $ids -notcontains [int]$_.ProcessId }
    $grew = [bool]$more
    if ($more) { $ids += [int[]]$more.ProcessId }
  }
  return $ids
}

function Get-TreeSample([int]$Root) {
  $ids = Get-TreeIds $Root
  $ps = Get-Process -Id $ids -ErrorAction SilentlyContinue
  if (-not $ps) { throw "no '$Name' processes" }
  # Private working set per PID via WMI perf class (no trimming, read-only).
  $ws = Get-CimInstance Win32_PerfRawData_PerfProc_Process | Where-Object { $ids -contains [int]$_.IDProcess }
  [pscustomobject]@{
    Count = @($ps).Count
    PrivateMB = [math]::Round((($ps | Measure-Object PrivateMemorySize64 -Sum).Sum) / 1MB, 1)
    PrivateWsMB = [math]::Round((($ws | Measure-Object WorkingSetPrivate -Sum).Sum) / 1MB, 1)
  }
}

function Get-TreeCpuMs([int]$Root) {
  $ms = 0
  Get-Process -Id (Get-TreeIds $Root) -ErrorAction SilentlyContinue | ForEach-Object { $ms += $_.TotalProcessorTime.TotalMilliseconds }
  return $ms
}

function Measure-Tree([int]$Root) {
  $s = 1..$Samples | ForEach-Object { if ($_ -gt 1) { Start-Sleep -Seconds $Interval }; Get-TreeSample $Root }
  $mid = [int][math]::Floor($Samples / 2)
  $res = [ordered]@{
    Processes = ($s | Select-Object -Last 1).Count
    PrivateBytesMB = ($s.PrivateMB | Sort-Object)[$mid]
    PrivateWorkingSetMB = ($s.PrivateWsMB | Sort-Object)[$mid]
  }
  if ($IdleSeconds -gt 0) {
    # The tree is fixed while idle; sum CPU over the same ids at both ends.
    $cpu0 = Get-TreeCpuMs $Root
    Start-Sleep -Seconds $IdleSeconds
    $cpu1 = Get-TreeCpuMs $Root
    $res.CpuPercentOfOneCore = [math]::Round(($cpu1 - $cpu0) / ($IdleSeconds * 10), 2)
  }
  return [pscustomobject]$res
}

if (-not $Exe) {
  Measure-Tree 0 | Format-List | Out-String
  return
}

# Launch mode.
. (Join-Path $PSScriptRoot 'veil-test.ps1')
Add-Type -Namespace VeilMeasure -Name W -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr a, int x, int y, int cx, int cy, uint f);' -ErrorAction SilentlyContinue
if ($IdleSeconds -le 0) { $IdleSeconds = 60 }
$Exe = (Resolve-Path $Exe).Path
$rows = @()
foreach ($u in $Ui) {
  for ($r = 1; $r -le $Runs; $r++) {
    $data = Join-Path $env:TEMP "veil-measure-$u"
    if (Test-Path $data) { Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue }
    $sdir = Join-Path $data 'Default\veil'
    New-Item -ItemType Directory -Force $sdir | Out-Null
    # No welcome flow; nothing else changed from a new profile.
    [IO.File]::WriteAllText((Join-Path $sdir 'settings.toml'), "onboarding_version = 2`n")
    $env:VEIL_DISPLAY = 'secondary'; $env:VEIL_DEBUG_NO_ACTIVATE = '1'; $env:VEIL_USER_DATA = $data
    $env:VEIL_START_URLS = $Url; $env:VEIL_UI = $u; $env:VEIL_LOG = 'warn'
    $proc = Start-Process $Exe -PassThru
    $hwnd = 0
    for ($i = 0; $i -lt 60 -and $hwnd -eq 0; $i++) {
      Start-Sleep -Milliseconds 500
      $w = Get-VeilWindows $proc.Id | Where-Object { $_.Title } | Select-Object -First 1
      if ($w) { $hwnd = $w.Hwnd }
    }
    if ($hwnd -eq 0) { Stop-Process -Id $proc.Id -ErrorAction SilentlyContinue; throw 'Unlisted window did not appear' }
    # Same size every run; position on the secondary monitor is left to VEIL_DISPLAY.
    [void][VeilMeasure.W]::SetWindowPos([IntPtr]$hwnd, [IntPtr]::Zero, 0, 0, $Width, $Height, 0x0016)
    Start-Sleep -Seconds $Settle
    $m = Measure-Tree $proc.Id
    $rows += [pscustomobject]@{ Ui = $u; Run = $r; Processes = $m.Processes; PrivateMB = $m.PrivateBytesMB; PrivateWsMB = $m.PrivateWorkingSetMB; CpuPct = $m.CpuPercentOfOneCore }
    Write-Host ("{0,-12} run {1}: {2} procs, private {3} MB, private WS {4} MB, idle CPU {5} %" -f $u, $r, $m.Processes, $m.PrivateBytesMB, $m.PrivateWorkingSetMB, $m.CpuPercentOfOneCore)
    Stop-VeilTest ([pscustomobject]@{ Pid = $proc.Id; Hwnd = $hwnd })
    Start-Sleep -Seconds 3
  }
}
Remove-Item Env:VEIL_UI -ErrorAction SilentlyContinue
$rows | Format-Table -AutoSize | Out-String
foreach ($g in ($rows | Group-Object Ui)) {
  $cpu = $g.Group.CpuPct | Measure-Object -Minimum -Maximum
  $mem = $g.Group.PrivateMB | Measure-Object -Minimum -Maximum
  "{0}: idle CPU {1}-{2} % of one core, private bytes {3}-{4} MB" -f $g.Name, $cpu.Minimum, $cpu.Maximum, $mem.Minimum, $mem.Maximum
}
