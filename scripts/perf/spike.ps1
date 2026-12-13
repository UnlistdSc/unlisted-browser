# GPUI rendering spike (Nero): frame interval while the window re-renders every frame with N copies
# of one primitive painted over it (VEIL_SPIKE / VEIL_SPIKE_N, ui-test-hooks build only).
# Output: %TEMP%\unl-p1-spike.log. Debug build, secondary monitor, own temp profile.
param([string]$Cases = 'base:0,grad:10,grad:50,grad:200,edge:50,edge:200,shadow:10,shadow:50,shadow:100,text:1,text:4,text:12,grain:1,grainone:1,grainone:4')
$sp = $env:TEMP; . (Join-Path $PSScriptRoot 'lib.ps1')
$log = "$sp\unl-p1-spike.log"; Remove-Item $log -ErrorAction SilentlyContinue
function L($m) { Add-Content $log $m }
function Pct($a, $p) { $v = @($a | sort); if (-not $v.Count) { return 0 }; $v[[math]::Min($v.Count - 1, [int][math]::Floor($v.Count * $p))] }
$env:VEIL_DISPLAY = 'secondary'; $env:VEIL_DEBUG_NO_ACTIVATE = '1'
foreach ($c in $Cases.Split(',')) {
  $mode, $n = $c.Split(':')
  $env:VEIL_SPIKE = $mode; $env:VEIL_SPIKE_N = $n
  $t = Start-P1 "$script:Fx/plain.html"
  Start-Sleep -Milliseconds 3500
  $w0 = Read-W $t; Start-Sleep -Milliseconds 2500; $w1 = Read-W $t
  $rec = @($w1.frames.recent); $dts = @($rec | select -Skip 1 | % { [double]$_[1] })
  $fps = [math]::Round(($w1.frames.total - $w0.frames.total) / 2.5, 1)
  L ("{0,-9} N={1,-4} frames/s={2,-5} interval mean={3:N1} p50={4:N1} p95={5:N1} max={6:N1} ms (n={7})" -f $mode, $n, $fps, ($dts | Measure-Object -Average).Average, (Pct $dts 0.5), (Pct $dts 0.95), (Pct $dts 1.0), $dts.Count)
  Stop-VeilTest $t
}
Remove-Item Env:VEIL_SPIKE, Env:VEIL_SPIKE_N -ErrorAction SilentlyContinue
