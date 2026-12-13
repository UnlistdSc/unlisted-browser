# D-020 runtime check: URLs on the launch command line and a relayed second launch.
#   scripts/dev.ps1 cargo build -p veil-desktop --lib --features ui-test-hooks
#   (copy target/debug/unlisted.dll over <BuildDir>\Unlisted.dll, BuildDir = a private copy of a bundle)
#   powershell -File scripts/test-external-open.ps1 -BuildDir "$env:TEMP\veil-build-default-browser"
# Uses only the test driver (second monitor, no focus steal, own profile dir). Only processes
# this script started (by PID) are ever stopped. Never touches the registry.
param([string]$BuildDir = (Join-Path $env:TEMP 'veil-build-default-browser'))

. (Join-Path $PSScriptRoot 'veil-test.ps1')
$exe = Join-Path $BuildDir 'Unlisted.exe'
$data = Join-Path $env:TEMP 'veil-test-external-open'
if (Test-Path $data) { Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue }
New-Item -ItemType Directory -Force $data | Out-Null
$state = Join-Path $data 'ui-state.json'
$env:VEIL_DISPLAY = 'secondary'; $env:VEIL_DEBUG_NO_ACTIVATE = '1'; $env:VEIL_USER_DATA = $data
$env:VEIL_LOG = 'info,veil_ui=debug,veil_cef=debug'; $env:VEIL_TEST_STATE = $state
Remove-Item Env:VEIL_START_URLS -ErrorAction SilentlyContinue

function Show-Tabs([string]$label) {
    $s = Get-Content -Raw -LiteralPath $state | ConvertFrom-Json
    $s | ConvertTo-Json -Depth 6 -Compress | Out-File (Join-Path $data "dump-$label.json")
    "$label : $($s.windows.PSObject.Properties.Count) window(s)"
}

$fixture = 'file:///' + ((Join-Path (Split-Path $PSScriptRoot -Parent) 'tests\fixtures\plain.html') -replace '\\', '/')
# (a) first launch with an address, a switch and a rejected scheme.
$p1 = Start-Process $exe -PassThru -ArgumentList @('--lang=en-US', 'javascript:alert(1)', 'https://example.com/first')
for ($i = 0; $i -lt 60; $i++) { Start-Sleep -Milliseconds 500; $p1.Refresh(); if ($p1.MainWindowHandle -ne 0) { break } }
$t = [pscustomobject]@{ Pid = $p1.Id; Hwnd = [long]$p1.MainWindowHandle; State = $state; Data = $data }
Start-Sleep -Seconds 6
Show-Tabs 'first'

# (b) second launch: must add a tab to the first instance and exit by itself.
$p2 = Start-Process $exe -PassThru -ArgumentList @('--single-argument', 'https://example.org/second one')
$exited = $p2.WaitForExit(20000)
"second process exited on its own: $exited (exit code $(if ($exited) { $p2.ExitCode } else { 'n/a' }))"
Start-Sleep -Seconds 4
Show-Tabs 'second'
$p3 = Start-Process $exe -PassThru -ArgumentList @($fixture)
$null = $p3.WaitForExit(20000)
Start-Sleep -Seconds 3
Show-Tabs 'third'
$p1.Refresh()
"first instance still running before close: $(-not $p1.HasExited)"
if (-not $p1.HasExited) { Save-VeilShot $t (Join-Path $data 'shot.png') }
Stop-VeilTest $t
$null = $p1.WaitForExit(15000)
"first instance exited after close: $($p1.HasExited)"
