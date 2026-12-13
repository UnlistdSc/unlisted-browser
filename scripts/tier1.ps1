# Scripted Tier 1 UI checks (Obsidian PDR §15) on an isolated test instance.
# Needs a debug build with the `ui-test-hooks` feature (see scripts/veil-test.ps1).
#   powershell -File scripts/tier1.ps1 [-Exe <Unlisted.exe>] [-Runs 20]
param([string]$Exe = (Join-Path $env:TEMP 'veil-build2\Unlisted.exe'), [int]$Runs = 20)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'veil-test.ps1')

$results = New-Object System.Collections.Generic.List[object]
function Report([string]$Id, [bool]$Ok, [string]$Detail) {
    $results.Add([pscustomobject]@{ Check = $Id; Result = $(if ($Ok) { 'PASS' } else { 'FAIL' }); Detail = $Detail })
}
function Overlays($w) { @($w.overlays | ForEach-Object { $_.kind }) }
function Clean($s) {
    $p = @($s.windows.PSObject.Properties)
    # `stack` lists fading entries too: nothing may be left behind once an overlay closed.
    $p.Count -ge 1 -and @($p[0].Value.overlays).Count -eq 0 -and @($p[0].Value.stack).Count -eq 0 -and $null -eq $p[0].Value.input_blocked_view -and $s.cef_pending_menu_callbacks -eq 0
}
# The engine re-enables the page on its own thread a few ms after the UI state is clean.
function Wait-PageEnabled { $sw = [Diagnostics.Stopwatch]::StartNew(); while (-not (Test-VeilPageEnabled $t) -and $sw.ElapsedMilliseconds -lt 2000) { Start-Sleep -Milliseconds 20 }; Test-VeilPageEnabled $t }
function HasOverlay($kind) { { param($s) @(@($s.windows.PSObject.Properties)[0].Value.overlays | Where-Object { $_.kind -eq $kind }).Count -eq 1 }.GetNewClosure() }

# The first-run welcome flow is suppressed: it is its own window and not part of Tier 1.
$t = Start-VeilTest -Exe $Exe -Fixture plain -Settings 'onboarding_version = 1'
try {
    # M01: right-click page -> page menu -> Escape -> clean (menu answered, page re-enabled), xN
    $fail = 0
    for ($i = 1; $i -le $Runs; $i++) {
        $en = Wait-PageEnabled
        Send-VeilPageClick $t 300 260 -Right
        $open = Wait-VeilState $t (HasOverlay 'page_context_menu')
        $blocked = -not (Test-VeilPageEnabled $t)
        Send-VeilKey $t 0x1B
        $closed = Wait-VeilState $t { param($s) Clean $s }
        if (-not ($open -and $blocked -and $closed)) { $fail++; Write-Host "M01 run $i enabled=$en open=$open blocked=$blocked closed=$closed" }
    }
    Report 'M01' ($fail -eq 0) "right-click/Escape x$Runs, failures=$fail"

    # M02: right-click -> outside click over the page (lands on the UI) -> clean, page not activated, xN
    $fail = 0
    for ($i = 1; $i -le $Runs; $i++) {
        $en = Wait-PageEnabled
        Send-VeilPageClick $t 300 260 -Right
        $open = Wait-VeilState $t (HasOverlay 'page_context_menu')
        $w = Get-VeilWindow $t
        Send-VeilClick $t 900 700   # window coords over the page area, away from the menu
        $closed = Wait-VeilState $t { param($s) Clean $s }
        if (-not ($open -and $closed)) { $fail++; Write-Host "M02 run $i enabled=$en open=$open closed=$closed" }
    }
    Report 'M02' ($fail -eq 0) "right-click/outside click x$Runs, failures=$fail"

    # M04: right-click twice in a row -> one menu, no stale engine callback
    Send-VeilPageClick $t 300 260 -Right; [void](Wait-VeilState $t (HasOverlay 'page_context_menu'))
    Send-VeilPageClick $t 320 300 -Right; Start-Sleep -Milliseconds 600
    $w = Get-VeilWindow $t
    $one = @($w.overlays).Count -eq 1 -and $w.cef_pending -le 1
    Send-VeilKey $t 0x1B
    $closed = Wait-VeilState $t { param($s) Clean $s }
    Report 'M04' ($one -and $closed) "menus=$(@($w.overlays).Count) pending=$($w.cef_pending) closed=$closed"

    # M11: palette (Ctrl+K from the page) and Clear data modal (Ctrl+Shift+Del) close on Escape
    Send-VeilKey $t 0x4B -Ctrl -Page
    $open = Wait-VeilState $t (HasOverlay 'palette')
    Send-VeilKey $t 0x1B
    $closed = Wait-VeilState $t { param($s) Clean $s }
    Report 'M11-palette' ($open -and $closed) "open=$open closed=$closed"

    Send-VeilKey $t 0x2E -Ctrl -Shift -Page
    $open = Wait-VeilState $t (HasOverlay 'modal_clear_data')
    Send-VeilKey $t 0x1B
    $closed = Wait-VeilState $t { param($s) Clean $s }
    Report 'M11-modal' ($open -and $closed) "open=$open closed=$closed"

    # M01 again after everything above: right-click still works
    Send-VeilPageClick $t 300 260 -Right
    $open = Wait-VeilState $t (HasOverlay 'page_context_menu')
    Send-VeilKey $t 0x1B
    $closed = Wait-VeilState $t { param($s) Clean $s }
    Report 'M01-after' ($open -and $closed) "open=$open closed=$closed"
} finally {
    Stop-VeilTest $t
}

$results | Format-Table -AutoSize | Out-String -Width 200 | Write-Host
if (@($results | Where-Object Result -eq 'FAIL').Count -gt 0) { exit 1 }
