# Split view (D-029) at runtime: open, divider drag, double click, stacked, leave and return,
# focus by clicking the other pane, close a pane. Local fixtures only (no network).
# Isolated test instance (own profile, second monitor, posted input to VEIL's own windows only).
# Needs the ui-test-hooks build described in scripts/veil-test.ps1:
#   powershell -NoProfile -File scripts/split-qa.ps1 [-Exe <Unlisted.exe>]
param([string]$Exe = (Join-Path $env:TEMP 'veil-build2\Unlisted.exe'), [string]$Shots = (Join-Path $env:TEMP 'veil-split-qa'))
. (Join-Path $PSScriptRoot 'veil-test.ps1')
New-Item -ItemType Directory -Force $Shots | Out-Null
$fx = 'file:///' + ((Join-Path $script:VeilRoot 'tests\fixtures') -replace '\\', '/')
$urls = "$fx/plain.html,$fx/long.html,$fx/clicks.html"
$t = Start-VeilTest -Exe $Exe -Url $urls -Settings "onboarding_version = 2`nsearch_suggestions = false`n[appearance]`nauto_hide = 'off'"
Add-Type -Namespace SplitQa -Name W -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetWindowPos(System.IntPtr h, System.IntPtr a, int x, int y, int cx, int cy, uint f);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern System.IntPtr FindWindowExW(System.IntPtr p, System.IntPtr after, string cls, string title);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(System.IntPtr h);
[DllImport("user32.dll")] public static extern bool GetWindowRect(System.IntPtr h, out RECT r);
[DllImport("user32.dll")] public static extern bool ScreenToClient(System.IntPtr h, ref POINT p);
public struct RECT { public int L, T, R, B; }
public struct POINT { public int X, Y; }
'@ -ErrorAction SilentlyContinue
# The visible engine view whose left edge is at client x = $X (host, widget, render windows).
function PaneHwnds([int]$X, [int]$Y) {
    $h = [IntPtr]::Zero
    while ($true) {
        $h = [SplitQa.W]::FindWindowExW([IntPtr]$t.Hwnd, $h, 'CefBrowserWindow', [NullString]::Value)
        if ($h -eq [IntPtr]::Zero) { return $null }
        if (-not [SplitQa.W]::IsWindowVisible($h)) { continue }
        $r = New-Object SplitQa.W+RECT; [void][SplitQa.W]::GetWindowRect($h, [ref]$r)
        $p = New-Object SplitQa.W+POINT; $p.X = $r.L; $p.Y = $r.T; [void][SplitQa.W]::ScreenToClient([IntPtr]$t.Hwnd, [ref]$p)
        if ([math]::Abs($p.X - $X) -le 2 -and [math]::Abs($p.Y - $Y) -le 2) {
            $w = [SplitQa.W]::FindWindowExW($h, [IntPtr]::Zero, 'Chrome_WidgetWin_1', [NullString]::Value)
            $rw = [SplitQa.W]::FindWindowExW($w, [IntPtr]::Zero, 'Chrome_RenderWidgetHostHWND', [NullString]::Value)
            return [pscustomobject]@{ Host = [long]$h; Widget = [long]$w; Render = [long]$rw }
        }
    }
}
function PaneWidget([int]$X, [int]$Y) { (PaneHwnds $X $Y).Widget }
# With several views the first engine window is not necessarily the active one: pick the view
# of the active tab (its pane, or the page card).
function Get-VeilPageHwnd([object]$T) {
    $w = Get-VeilWindow $T
    $x = $w.viewport[0]; $y = $w.viewport[1]
    $mine = @($w.split.views) | Where-Object { "TabId($($_.tab))" -eq $w.active_tab } | Select-Object -First 1
    if ($w.split.shown -and $mine) { $x = $mine.x; $y = $mine.y }
    return PaneHwnds $x $y
}
[SplitQa.W]::SetWindowPos([IntPtr]$t.Hwnd, [IntPtr]::Zero, -1920, 0, 1366, 768, 0x0014) | Out-Null
$res = New-Object System.Collections.Generic.List[object]
function Check($id, [bool]$ok, $detail) { $res.Add([pscustomobject]@{ Id = $id; Result = $(if ($ok) { 'PASS' } else { 'FAIL' }); Detail = $detail }) }
function W { Get-VeilWindow $t }
function Split { (W).split }
function Views { @((Split).views) }
function Palette([string]$q) {
    Send-VeilKey $t 0x4B -Ctrl -Page:((W).focus -eq 'none_or_page'); Start-Sleep -Milliseconds 500
    Send-VeilText $t $q; Start-Sleep -Milliseconds 400
    Send-VeilKey $t 0x0D; Start-Sleep -Milliseconds 700
}
function Divider { $v = @(Views); if ($v.Count -lt 2) { return $null }; $a = $v | Sort-Object x, y | Select-Object -First 1; $b = $v | Sort-Object x, y | Select-Object -Last 1
    if ((Split).stacked) { return @([int]($a.x + $a.w / 2), [int](($a.y + $a.h + $b.y) / 2)) } else { return @([int](($a.x + $a.w + $b.x) / 2), [int]($a.y + $a.h / 2)) } }

try {
    Start-Sleep -Seconds 4
    Send-VeilPageClick $t 600 400; Start-Sleep -Milliseconds 400
    # The third tab (clicks.html) is active; select the first.
    Send-VeilKey $t 0x31 -Ctrl -Page:((W).focus -eq 'none_or_page'); Start-Sleep -Milliseconds 800

    Send-VeilPageClick $t 600 400; Start-Sleep -Milliseconds 400
    # S1 open with the shortcut (posted Ctrl+Alt+S); the command bar is the fallback.
    Send-VeilKey $t 0x53 -Ctrl -Alt -Page; Start-Sleep -Milliseconds 900
    $via = 'Ctrl+Alt+S'
    if (-not (Split) -or -not (Split).shown) { Palette 'split view'; $via = 'command bar' }
    $s = Split; $v = @(Views)
    $sideBySide = $v.Count -eq 2 -and ($v[0].y -eq $v[1].y) -and ([math]::Abs($v[0].w - $v[1].w) -le 1)
    Check 'S1 open' ($s -and $s.shown -and $sideBySide) "via=$via shown=$($s.shown) views=$($v.Count) w=$($v[0].w)/$($v[1].w)"
    Save-VeilShot $t (Join-Path $Shots 's1-open.png')

    # S2 divider drag right by 200 px.
    $d = Divider; $r0 = (Split).ratio
    Send-VeilDrag $t $d[0] $d[1] ($d[0] + 200) $d[1] -Steps 10
    Start-Sleep -Milliseconds 500
    $r1 = (Split).ratio; $v = @(Views)
    Check 'S2 drag divider' ($r1 -gt $r0 + 0.1 -and (W).capture.split_drag -eq $false) "ratio $r0 -> $r1 w=$($v[0].w)/$($v[1].w)"
    Save-VeilShot $t (Join-Path $Shots 's2-drag.png')

    # S3 double click: even split again.
    $d = Divider
    Send-VeilClick $t $d[0] $d[1]; Start-Sleep -Milliseconds 60; Send-VeilClick $t $d[0] $d[1]; Start-Sleep -Milliseconds 500
    $r2 = (Split).ratio
    Check 'S3 double click resets' ([math]::Abs($r2 - 0.5) -lt 0.01) "ratio=$r2"

    # S4 stacked via the command bar.
    Palette 'side by side or stacked'
    $s = Split; $v = @(Views)
    Check 'S4 stacked' ($s.stacked -and $v.Count -eq 2 -and $v[0].x -eq $v[1].x) "stacked=$($s.stacked) y=$($v[0].y)/$($v[1].y)"
    Save-VeilShot $t (Join-Path $Shots 's4-stacked.png')
    Palette 'side by side or stacked'

    # S5 click into the other pane: it becomes the active tab.
    $active0 = (W).active_tab
    $other = Views | Where-Object { "TabId($($_.tab))" -ne $active0 } | Select-Object -First 1
    $pw = PaneWidget $other.x $other.y
    if ($pw) { Send-VeilMouse $pw ([int]($other.w / 2)) 200 }
    Start-Sleep -Milliseconds 800
    $active1 = (W).active_tab
    Check 'S5 click other pane focuses it' ($active1 -eq "TabId($($other.tab))") "active $active0 -> $active1 (other=$($other.tab))"

    # S6 another tab (the second, not in the pair) shows alone; S7 back to a pane shows both.
    Send-VeilKey $t 0x32 -Ctrl -Page:((W).focus -eq 'none_or_page'); Start-Sleep -Milliseconds 800
    $s = Split; $v = @(Views)
    Check 'S6 other tab alone' ($s -and -not $s.shown -and $v.Count -eq 1) "shown=$($s.shown) views=$($v.Count)"
    Send-VeilKey $t 0x31 -Ctrl -Page:((W).focus -eq 'none_or_page'); Start-Sleep -Milliseconds 800
    $s = Split
    Check 'S7 back to the pair' ($s.shown -and @(Views).Count -eq 2) "shown=$($s.shown) views=$(@(Views).Count)"

    # S8 close the active pane: the other one fills the card.
    Send-VeilKey $t 0x57 -Ctrl -Page:((W).focus -eq 'none_or_page'); Start-Sleep -Milliseconds 900
    $w = W
    Check 'S8 close a pane' (-not $w.split -and $w.tabs -eq 2) "split=$($w.split) tabs=$($w.tabs)"
    Save-VeilShot $t (Join-Path $Shots 's8-closed.png')
} finally {
    Stop-VeilTest $t
}
$res | Format-Table -AutoSize | Out-String -Width 200
