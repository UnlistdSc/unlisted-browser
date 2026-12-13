param([string]$Exe, [int]$Runs = 3, [string]$Label = 'x', [switch]$KeepProfile)
. (Join-Path $PSScriptRoot '..\veil-test.ps1')
$fx = 'file:///' + ((Join-Path $script:VeilRoot 'tests\fixtures\plain.html') -replace '\\','/')
$data = Join-Path $env:TEMP 'unl-p1-startup'
if (Test-Path $data) { Remove-Item -Recurse -Force $data }
for ($r=1; $r -le $Runs; $r++) {
  if (-not $KeepProfile -or $r -eq 1) { if (Test-Path $data) { Remove-Item -Recurse -Force $data }; New-Item -ItemType Directory -Force "$data\Default\veil" | Out-Null; [IO.File]::WriteAllText("$data\Default\veil\settings.toml","onboarding_version = 2`n") }
  $state = Join-Path $data 'ui-state.json'; Remove-Item $state -ErrorAction SilentlyContinue
  $env:VEIL_DISPLAY='secondary'; $env:VEIL_DEBUG_NO_ACTIVATE='1'; $env:VEIL_USER_DATA=$data; $env:VEIL_START_URLS=$fx; $env:VEIL_LOG='warn'; $env:VEIL_TEST_STATE=$state
  $sw=[Diagnostics.Stopwatch]::StartNew()
  $p = Start-Process $Exe -PassThru
  $tw=$null; $tl=$null; $hwnd=0
  while ($sw.ElapsedMilliseconds -lt 60000 -and -not $tl) {
    if (-not $tw) { $w = Get-VeilWindows $p.Id | ? { $_.Title } | select -First 1; if ($w) { $tw=$sw.ElapsedMilliseconds; $hwnd=$w.Hwnd } }
    if (Test-Path $state) { try { $s = Get-Content -Raw $state | ConvertFrom-Json; $win=@($s.windows.PSObject.Properties)[0].Value; if ($win.page -eq 'live' -and $win.active_url -like 'file:*') { $tl=$sw.ElapsedMilliseconds } } catch {} }
    Start-Sleep -Milliseconds 20
  }
  "$Label run $r : window visible ${tw} ms ; plain.html live (state) ${tl} ms"
  Start-Sleep 3
  [void][VeilTest.W]::PostMessageW([IntPtr]$hwnd,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
  try { Wait-Process -Id $p.Id -Timeout 20 -ErrorAction Stop } catch { 'timeout closing' }
  Start-Sleep 2
}

