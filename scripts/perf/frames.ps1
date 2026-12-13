# Frame timing of the sidebar toggle (Ctrl+Shift+S) and a space switch (palette "next space"),
# from the `frames` ring of the ui-test-hooks dump (render intervals) and the animated values.
# Hooks build only. Each round: frames rendered between the key and 1.2 s later; the first interval
# (idle gap before the animation) is dropped.
$sp = $env:TEMP; . (Join-Path $PSScriptRoot 'lib.ps1')
$log = "$sp\unl-p1-frames.log"; Remove-Item $log -ErrorAction SilentlyContinue
function L($m) { Add-Content $log $m }
function Pct($a, $p) { $v = @($a | sort); if (-not $v.Count) { return 0 }; $v[[math]::Min($v.Count - 1, [int][math]::Floor($v.Count * $p))] }
function Report([string]$tag, $w0, $w1) {
  $n = [int]($w1.frames.total - $w0.frames.total)
  $rec = @($w1.frames.recent); $take = [math]::Min($n, $rec.Count)
  $run = @($rec | select -Last $take)
  if ($run.Count -lt 2) { L "$tag : frames=$n (too few)"; return }
  $dts = @($run | select -Skip 1 | % { [double]$_[1] })
  # the animation = the frames up to the first gap > 100 ms
  $cut = @(); foreach ($d in $dts) { if ($d -gt 100) { break }; $cut += $d }
  $span = ($cut | Measure-Object -Sum).Sum
  # Each frame's own work (render to present, third value of `recent`): an interval also holds
  # idle time between unrelated frames (a click is three: move, press, release, 40 ms apart).
  $work = @($run | select -First ($cut.Count + 1) | ? { $_.Count -gt 2 } | % { [double]$_[2] })
  $wtxt = if ($work.Count) { ", work mean={0:N1} max={1:N1} ms, >33 ms: {2}" -f ($work | Measure-Object -Average).Average, (Pct $work 1.0), @($work | ? { $_ -gt 33 }).Count } else { '' }
  L ("{0} : frames rendered={1}, animation frames={2}, span={3:N0} ms, interval mean={4:N1} p50={5:N1} p95={6:N1} max={7:N1} ms, >20 ms: {8}, >33 ms: {9}{10}" -f $tag, $n, $cut.Count, $span, ($cut | Measure-Object -Average).Average, (Pct $cut 0.5), (Pct $cut 0.95), (Pct $cut 1.0), @($cut | ? { $_ -gt 20 }).Count, @($cut | ? { $_ -gt 33 }).Count, $wtxt)
}
$spaces = "`n[[spaces]]`nid = 1`nname = 'Personal'`nicon = ''`n`n[[spaces]]`nid = 2`nname = 'Work'`nicon = ''`n"
$t = Start-P1 "$script:Fx/plain.html,$script:Fx/long.html,$script:Fx/clicks.html" $spaces
foreach ($round in 1..6) {
  Send-VeilClick $t 100 560; Start-Sleep -Milliseconds 500
  $w0 = Read-W $t; $series = @()
  Send-FastKey $t 0x53 -Ctrl -Shift
  while ($script:KeySw.ElapsedMilliseconds -lt 1200) { $w = Read-W $t; $sb = @($w.animating) | ? { $_[0] -eq "sidebar-w" } | select -First 1; if ($sb) { $series += "{0}:{1:N0}" -f $script:KeySw.ElapsedMilliseconds, $sb[3] }; Start-Sleep -Milliseconds 4 }
  $w1 = Read-W $t
  Report "sidebar toggle round $round" $w0 $w1
  if ($round -eq 1) { L "  sidebar_w samples (ms:px, polled, last 12): $((($series | select -Unique) | select -Last 12) -join ' ')" }
}
L '== space switch via palette (Ctrl+K, "next space", Enter)'
foreach ($round in 1..3) {
  Send-VeilClick $t 100 560; Start-Sleep -Milliseconds 500
  Send-VeilKey $t 0x4B -Ctrl; Start-Sleep -Milliseconds 700; Send-VeilText $t 'next space'; Start-Sleep -Milliseconds 500
  $w0 = Read-W $t; $ph = @(); $last = ''
  Send-FastKey $t 0x0D
  while ($script:KeySw.ElapsedMilliseconds -lt 1500) { $w = Read-W $t; $s = if ($w.space_anim) { "$($w.space_anim.phase)@$([int]$w.space_anim.elapsed_ms)ms" } else { 'none' }; $k = ($s -replace '@.*', ''); if ($k -ne $last) { $ph += "$($script:KeySw.ElapsedMilliseconds)ms:$s"; $last = $k }; Start-Sleep -Milliseconds 3 }
  $w1 = Read-W $t
  Report "space switch round $round (to space tab $($w1.active_tab))" $w0 $w1
  L "  phases seen (key-relative): $($ph -join ' | ')"
}
Stop-VeilTest $t; L DONE
