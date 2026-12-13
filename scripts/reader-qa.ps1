# Reader mode (D-030) at runtime: detection after load, F9 on and off, keyboard scrolling,
# typography controls, the command bar, a page without an article, leaving by navigation.
# Local fixtures only (no network). Isolated test instance (own profile, second monitor, posted
# input to VEIL's own windows only). Needs the ui-test-hooks build described in
# scripts/veil-test.ps1:
#   powershell -NoProfile -File scripts/reader-qa.ps1 [-Exe <Unlisted.exe>]
param([string]$Exe = (Join-Path $env:TEMP 'veil-build2\Unlisted.exe'), [string]$Shots = (Join-Path $env:TEMP 'veil-reader-qa'))
. (Join-Path $PSScriptRoot 'veil-test.ps1')
New-Item -ItemType Directory -Force $Shots | Out-Null
$fx = 'file:///' + ((Join-Path $script:VeilRoot 'tests\fixtures') -replace '\\', '/')
$t = Start-VeilTest -Exe $Exe -Url "$fx/article.html,$fx/plain.html" -Settings "onboarding_version = 2`nsearch_suggestions = false`n[appearance]`nauto_hide = 'off'"
Add-Type -Namespace ReaderQa -Name W -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetWindowPos(System.IntPtr h, System.IntPtr a, int x, int y, int cx, int cy, uint f);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern System.IntPtr FindWindowExW(System.IntPtr p, System.IntPtr after, string cls, string title);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(System.IntPtr h);
'@ -ErrorAction SilentlyContinue
# Visible engine views in the window.
function VisibleViews {
    $n = 0; $h = [IntPtr]::Zero
    while ($true) {
        $h = [ReaderQa.W]::FindWindowExW([IntPtr]$t.Hwnd, $h, 'CefBrowserWindow', [NullString]::Value)
        if ($h -eq [IntPtr]::Zero) { return $n }
        if ([ReaderQa.W]::IsWindowVisible($h)) { $n++ }
    }
}
# The active tab's (visible) engine view, for page clicks and page keys.
function Get-VeilPageHwnd([object]$T) {
    $h = [IntPtr]::Zero
    while ($true) {
        $h = [ReaderQa.W]::FindWindowExW([IntPtr]$t.Hwnd, $h, 'CefBrowserWindow', [NullString]::Value)
        if ($h -eq [IntPtr]::Zero) { return $null }
        if (-not [ReaderQa.W]::IsWindowVisible($h)) { continue }
        $w = [ReaderQa.W]::FindWindowExW($h, [IntPtr]::Zero, 'Chrome_WidgetWin_1', [NullString]::Value)
        $rw = [ReaderQa.W]::FindWindowExW($w, [IntPtr]::Zero, 'Chrome_RenderWidgetHostHWND', [NullString]::Value)
        return [pscustomobject]@{ Host = [long]$h; Widget = [long]$w; Render = [long]$rw }
    }
}
[ReaderQa.W]::SetWindowPos([IntPtr]$t.Hwnd, [IntPtr]::Zero, -1920, 0, 1366, 800, 0x0014) | Out-Null
$res = New-Object System.Collections.Generic.List[object]
function Check($id, [bool]$ok, $detail) { $res.Add([pscustomobject]@{ Id = $id; Result = $(if ($ok) { 'PASS' } else { 'FAIL' }); Detail = $detail }) }
function W { Get-VeilWindow $t }
function Get-ReaderState { (W).reader }
function WaitR([scriptblock]$Cond, [int]$Ms = 4000) { $sw = [Diagnostics.Stopwatch]::StartNew(); while ($sw.ElapsedMilliseconds -lt $Ms) { $r = Get-ReaderState; if ($r -and (& $Cond $r)) { return $true }; Start-Sleep -Milliseconds 100 }; return $false }
function Palette([string]$q) {
    Send-VeilKey $t 0x4B -Ctrl -Page:((W).focus -eq 'none_or_page'); Start-Sleep -Milliseconds 500
    Send-VeilText $t $q; Start-Sleep -Milliseconds 400
    Send-VeilKey $t 0x0D; Start-Sleep -Milliseconds 900
}
# Keys go to the page while one is shown (posted page keys need a click into it first).
function Key([int]$Vk, [switch]$Ctrl) {
    if ((W).page -eq 'reader') { Send-VeilKey $t $Vk -Ctrl:$Ctrl }
    else { Send-VeilPageClick $t 600 400; Start-Sleep -Milliseconds 300; Send-VeilKey $t $Vk -Ctrl:$Ctrl -Page }
    Start-Sleep -Milliseconds 900
}
function F9 { Key 0x78 }

try {
    Start-Sleep -Seconds 4
    # plain.html (the last tab) is active: select the article.
    Send-VeilPageClick $t 600 400; Start-Sleep -Milliseconds 300
    Send-VeilKey $t 0x31 -Ctrl -Page; Start-Sleep -Milliseconds 300

    # R1 the loaded article is checked on its own: the toolbar offers reader view.
    $ok = WaitR { param($r) $r.available } 6000
    $r = Get-ReaderState
    Check 'R1 article detected' ($ok -and $r.title -eq 'How rivers shape the land') "available=$($r.available) title='$($r.title)' blocks=$($r.blocks)"
    Save-VeilShot $t (Join-Path $Shots 'r1-button.png')

    # R2 F9: the reader replaces the page; the engine view is hidden.
    Send-VeilPageClick $t 600 400; Start-Sleep -Milliseconds 300
    F9
    $w = W; $r = $w.reader
    Check 'R2 F9 opens reader' ($w.page -eq 'reader' -and $r.shown -and $r.blocks -eq 12 -and (VisibleViews) -eq 0) "page=$($w.page) blocks=$($r.blocks) views=$(VisibleViews) focused=$($r.focused)"
    Save-VeilShot $t (Join-Path $Shots 'r2-reader.png')

    # R3 keyboard scrolling (Page Down / End / Home) in the reader page.
    Send-VeilKey $t 0x22; Start-Sleep -Milliseconds 300
    $y1 = (Get-ReaderState).scroll_y
    Send-VeilKey $t 0x23; Start-Sleep -Milliseconds 300
    $y2 = (Get-ReaderState).scroll_y
    Send-VeilKey $t 0x24; Start-Sleep -Milliseconds 300
    $y3 = (Get-ReaderState).scroll_y
    Check 'R3 keyboard scroll' ($y1 -gt 0 -and $y2 -ge $y1 -and $y3 -eq 0) "pgdn=$y1 end=$y2 home=$y3"

    # R4 typography controls (bar positions for this 1366 x 800 window): larger text, sans,
    # wide column, sepia. The choice is a setting: it stays for the next article.
    $s0 = (Get-ReaderState).settings
    foreach ($x in 489, 598, 796, 964) { Send-VeilClick $t $x 61; Start-Sleep -Milliseconds 350 }
    $s1 = (Get-ReaderState).settings
    Check 'R4 typography controls' ($s0 -eq '19/Serif/Medium/Auto' -and $s1 -eq '20/Sans/Wide/Sepia') "before=$s0 after=$s1"
    Save-VeilShot $t (Join-Path $Shots 'r4-sepia.png')
    foreach ($x in 420, 549, 736, 862) { Send-VeilClick $t $x 61; Start-Sleep -Milliseconds 350 }

    # R4b F9 again: back to the page, its view visible.
    F9
    $w = W
    Check 'R4b F9 closes reader' ($w.page -eq 'live' -and -not $w.reader.shown -and (VisibleViews) -eq 1) "page=$($w.page) views=$(VisibleViews)"

    # R5 command bar opens it too.
    Palette 'reader view'
    $w = W
    Check 'R5 command bar' ($w.page -eq 'reader') "page=$($w.page)"
    Save-VeilShot $t (Join-Path $Shots 'r5-palette.png')

    # R6 another tab leaves the reader on screen for its own tab only; returning shows it again.
    Key 0x32 -Ctrl
    $w = W
    $other = $w.page -eq 'live' -and (VisibleViews) -eq 1
    $ok7 = WaitR { param($r) -not $r.pending } 4000
    $r = Get-ReaderState
    Check 'R6 page without an article' ($other -and $ok7 -and -not $r.available) "page=$($w.page) available=$($r.available) pending=$($r.pending)"
    F9
    Check 'R7 F9 on it does nothing but say so' ((W).page -eq 'live') "page=$((W).page)"
    Key 0x31 -Ctrl
    Check 'R8 back to the article tab: still in reader' ((W).page -eq 'reader' -and (VisibleViews) -eq 0) "page=$((W).page) views=$(VisibleViews)"

    # R9 navigating the tab ends the reader view.
    Send-VeilKey $t 0x4C -Ctrl; Start-Sleep -Milliseconds 600
    Send-VeilText $t "$fx/plain.html"; Send-VeilKey $t 0x0D; Start-Sleep -Milliseconds 1500
    $w = W
    Check 'R9 navigation leaves reader' ($w.page -eq 'live' -and -not $w.reader.shown -and (VisibleViews) -eq 1) "page=$($w.page) url=$($w.active_url) views=$(VisibleViews)"
} finally {
    Stop-VeilTest $t
}
$res | Format-Table -AutoSize | Out-String -Width 200
