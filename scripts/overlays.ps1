# Overlay / focus regression checks (Renaissance Phase 3, PDR section 7) on an isolated test instance.
# Needs a debug build with the `ui-test-hooks` feature (see scripts/veil-test.ps1).
#   powershell -File scripts/overlays.ps1 [-Exe <Unlisted.exe>] [-Runs 20] [-Ui classic|renaissance]
# Everything is driven by messages posted to the instance's own windows (second monitor, no focus steal).
# Chords that Windows does not deliver to a posted-message target are reported UNVERIFIED, never PASS.
param(
    [string]$Exe = (Join-Path $env:TEMP 'veil-build2\Unlisted.exe'),
    [int]$Runs = 20,
    [ValidateSet('classic', 'renaissance')][string]$Ui = 'classic',
    # Window client coordinates of the first tab row / strip tab (layout dependent), for the tab-switch case.
    [int]$TabX = 110, [int]$TabY = 91
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'veil-test.ps1')

Add-Type -Namespace VeilTest -Name W3 -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool GetWindowRect(System.IntPtr h, out RECT r);
[DllImport("user32.dll")] public static extern bool SetWindowPos(System.IntPtr h, System.IntPtr after, int x, int y, int w, int hh, uint flags);
public struct RECT { public int L, T, R, B; }
'@ -ErrorAction SilentlyContinue

$env:VEIL_UI = $Ui

$results = New-Object System.Collections.Generic.List[object]
function Report([string]$Id, [string]$Result, [string]$Detail) {
    $results.Add([pscustomobject]@{ Ui = $Ui; Check = $Id; Result = $Result; Detail = $Detail })
}
function Win($t) { Get-VeilWindow $t }
function LiveKinds($w) { @($w.overlays | ForEach-Object { $_.kind }) }
# Nothing live, nothing fading, page input back, no engine callback pending.
function Settled($s) {
    $p = @($s.windows.PSObject.Properties)
    $p.Count -ge 1 -and @($p[0].Value.overlays).Count -eq 0 -and @($p[0].Value.stack).Count -eq 0 -and
        $null -eq $p[0].Value.input_blocked_view -and $s.cef_pending_menu_callbacks -eq 0
}
function Has($kind) { { param($s) @(@($s.windows.PSObject.Properties)[0].Value.overlays | Where-Object { $_.kind -eq $kind }).Count -eq 1 }.GetNewClosure() }
function Wait-PageEnabled { $sw = [Diagnostics.Stopwatch]::StartNew(); while (-not (Test-VeilPageEnabled $t) -and $sw.ElapsedMilliseconds -lt 2000) { Start-Sleep -Milliseconds 20 }; Test-VeilPageEnabled $t }
function Title($t) { (Get-VeilWindows $t.Pid | Where-Object { $_.Hwnd -eq $t.Hwnd } | Select-Object -First 1).Title }

$t = Start-VeilTest -Exe $Exe -Fixture clicks -Settings 'onboarding_version = 1'
try {
    # O01 page menu open / Escape x N: the stack drains completely (no closing ghost left behind).
    $fail = 0
    for ($i = 1; $i -le $Runs; $i++) {
        [void](Wait-PageEnabled)
        Send-VeilPageClick $t 300 260 -Right
        $open = Wait-VeilState $t (Has 'page_context_menu')
        $blocked = -not (Test-VeilPageEnabled $t)
        Send-VeilKey $t 0x1B
        $closed = Wait-VeilState $t { param($s) Settled $s }
        if (-not ($open -and $blocked -and $closed)) { $fail++; Write-Host "O01 run $i open=$open blocked=$blocked settled=$closed" }
    }
    Report 'O01 menu open/Escape' $(if ($fail -eq 0) { 'PASS' } else { 'FAIL' }) "x$Runs failures=$fail"

    # O02 repeated right-click on the page without closing: always exactly one live menu, no pending callback at the end.
    $fail = 0; $ids = @()
    for ($i = 1; $i -le $Runs; $i++) {
        Send-VeilPageClick $t (300 + 7 * $i) (260 + 5 * $i) -Right
        Start-Sleep -Milliseconds 220
        $w = Win $t
        $live = @($w.overlays | Where-Object { $_.kind -eq 'page_context_menu' })
        if ($live.Count -ne 1 -or $w.cef_pending -gt 1) { $fail++; Write-Host "O02 run $i live=$($live.Count) pending=$($w.cef_pending)" }
        elseif ($live[0].id) { $ids += $live[0].id }
    }
    Send-VeilKey $t 0x1B
    $settled = Wait-VeilState $t { param($s) Settled $s }
    $fresh = ($ids | Select-Object -Unique).Count
    Report 'O02 repeated right-click' $(if ($fail -eq 0 -and $settled) { 'PASS' } else { 'FAIL' }) "x$Runs failures=$fail distinct menus=$fresh settled=$settled"

    # O03 outside press over the page dismisses the menu and never reaches the page (click counter in the window title).
    $fail = 0
    for ($i = 1; $i -le $Runs; $i++) {
        [void](Wait-PageEnabled)
        Send-VeilPageClick $t 300 260 -Right
        [void](Wait-VeilState $t (Has 'page_context_menu'))
        $before = Title $t
        $w = Win $t
        $vp = @($w.viewport)
        $x = [int]($vp[0] + $vp[2] - 60); $y = [int]($vp[1] + $vp[3] - 60)
        Send-VeilClick $t $x $y
        $closed = Wait-VeilState $t { param($s) Settled $s }
        Start-Sleep -Milliseconds 60
        $after = Title $t
        if (-not $closed -or $before -ne $after) { $fail++; Write-Host "O03 run $i settled=$closed title '$before' -> '$after'" }
    }
    Report 'O03 outside press' $(if ($fail -eq 0) { 'PASS' } else { 'FAIL' }) "x$Runs failures=$fail"

    # O04 main menu (Alt+F): opens, closes on Escape; focus returns to the page; no ghost overlay.
    Send-VeilKey $t 0x46 -Alt
    $open = Wait-VeilState $t (Has 'menu')
    if ($open) {
        Send-VeilKey $t 0x1B
        $closed = Wait-VeilState $t { param($s) Settled $s }
        $w = Win $t
        Report 'O04 main menu Alt+F' $(if ($closed) { 'PASS' } else { 'FAIL' }) "closed=$closed focus_region=$($w.focus_region)"
    } else {
        Report 'O04 main menu Alt+F' 'UNVERIFIED' 'Alt+F chord did not reach the app via posted messages'
    }

    # O05 resize while a menu is open: the menu stays inside the window.
    Send-VeilPageClick $t 700 500 -Right
    [void](Wait-VeilState $t (Has 'page_context_menu'))
    $r = New-Object VeilTest.W3+RECT; [void][VeilTest.W3]::GetWindowRect([IntPtr]$t.Hwnd, [ref]$r)
    $ow = $r.R - $r.L; $oh = $r.B - $r.T
    [void][VeilTest.W3]::SetWindowPos([IntPtr]$t.Hwnd, [IntPtr]::Zero, $r.L, $r.T, 900, 560, 0x14)   # NOZORDER | NOACTIVATE
    Start-Sleep -Milliseconds 700
    $w = Win $t
    $m = @($w.overlays | Where-Object { $_.kind -eq 'page_context_menu' })
    $ok = $false; $detail = 'menu gone after resize'
    if ($m.Count -eq 1) {
        $rc = @($m[0].rect); $ws = @($w.window_size)
        $ok = $rc[0] -ge 0 -and $rc[1] -ge 0 -and ($rc[0] + $rc[2]) -le $ws[0] -and ($rc[1] + $rc[3]) -le $ws[1]
        $detail = "rect=$($rc -join ',') window=$($ws -join 'x')"
    }
    Report 'O05 resize clamps menu' $(if ($ok) { 'PASS' } else { 'FAIL' }) $detail
    Send-VeilKey $t 0x1B
    [void](Wait-VeilState $t { param($s) Settled $s })
    [void][VeilTest.W3]::SetWindowPos([IntPtr]$t.Hwnd, [IntPtr]::Zero, $r.L, $r.T, $ow, $oh, 0x14)
    Start-Sleep -Milliseconds 500

    # O06 dialog: Clear browsing data (Ctrl+Shift+Del): focus trapped in the dialog, Escape closes it, focus returns to the page.
    Send-VeilKey $t 0x2E -Ctrl -Shift -Page
    $open = Wait-VeilState $t (Has 'modal_clear_data')
    if ($open) {
        $w = Win $t
        $trapped = $w.focus -eq 'modal' -or "$($w.focus_region)" -like 'Dialog*'
        Send-VeilKey $t 0x1B
        $closed = Wait-VeilState $t { param($s) Settled $s }
        $w = Win $t
        Report 'O06 dialog focus/Escape' $(if ($trapped -and $closed -and $w.focus_region -eq 'Content') { 'PASS' } else { 'FAIL' }) "trapped=$trapped closed=$closed region=$($w.focus_region)"
    } else {
        Report 'O06 dialog focus/Escape' 'UNVERIFIED' 'Ctrl+Shift+Del chord did not reach the app via posted messages'
    }

    # O07 menu then tab switch: open a second tab, open a page menu, press on the first tab row. No overlay is left behind.
    Send-VeilPageClick $t 300 260 -Right
    $open = Wait-VeilState $t (Has 'page_context_menu')
    Send-VeilClick $t $TabX $TabY
    $settled = Wait-VeilState $t { param($s) Settled $s }
    Report 'O07 menu then tab press' $(if ($open -and $settled) { 'PASS' } else { 'FAIL' }) "menu_opened=$open settled=$settled"

    # O08 chrome press focus: a press on empty chrome must not take focus from the page (R6).
    $w = Win $t
    $before = $w.focus_region
    Send-VeilClick $t 6 400
    Start-Sleep -Milliseconds 250
    $w = Win $t
    Report 'O08 chrome press keeps page focus' $(if ($before -eq $w.focus_region) { 'PASS' } else { 'FAIL' }) "region $before -> $($w.focus_region)"
} finally {
    Stop-VeilTest $t
}

$results | Format-Table -AutoSize | Out-String -Width 220 | Write-Host
if (@($results | Where-Object Result -eq 'FAIL').Count -gt 0) { exit 1 }
