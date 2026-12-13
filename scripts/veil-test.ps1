# VEIL UI test driver (Obsidian PDR §4). Dot-source it:  . scripts/veil-test.ps1
#
# Drives ONE isolated test instance (own profile dir, second monitor, no focus steal) through the
# same message path as real OS input: messages are posted to that instance's own windows only,
# never global SendInput, so the user's foreground apps are not touched. Screenshots use
# PrintWindow on the instance's own HWND. State comes from the `ui-test-hooks` dump
# (VEIL_TEST_STATE), so the instance must be a debug build with that feature:
#   scripts/dev.ps1 cargo build -p veil-desktop --lib --features ui-test-hooks
# and a copy of dist/debug whose Unlisted.dll is replaced by target/debug/unlisted.dll.

Add-Type -Namespace VeilTest -Name W -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool PostMessageW(System.IntPtr h, uint m, System.IntPtr w, System.IntPtr l);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern System.IntPtr FindWindowExW(System.IntPtr p, System.IntPtr after, string cls, string title);
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(System.IntPtr h, System.IntPtr pid);
[DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
[DllImport("user32.dll")] public static extern bool AttachThreadInput(uint a, uint b, bool attach);
[DllImport("user32.dll")] public static extern bool GetKeyboardState(byte[] s);
[DllImport("user32.dll")] public static extern bool SetKeyboardState(byte[] s);
[DllImport("user32.dll")] public static extern uint MapVirtualKeyW(uint code, uint type);
[DllImport("user32.dll")] public static extern bool IsWindowEnabled(System.IntPtr h);
[DllImport("user32.dll")] public static extern bool GetClientRect(System.IntPtr h, out RECT r);
[DllImport("user32.dll")] public static extern bool PrintWindow(System.IntPtr h, System.IntPtr dc, uint flags);
public struct RECT { public int L, T, R, B; }
'@ -ErrorAction SilentlyContinue
Add-Type -Namespace VeilTest -Name W2 -MemberDefinition @'
public delegate bool EnumProc(System.IntPtr h, System.IntPtr l);
[DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, System.IntPtr l);
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(System.IntPtr h, out uint pid);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowTextW(System.IntPtr h, System.Text.StringBuilder s, int n);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(System.IntPtr h);
'@ -ErrorAction SilentlyContinue
Add-Type -AssemblyName System.Drawing

$script:VeilRoot = Split-Path $PSScriptRoot -Parent

# Visible top-level windows of one process (handle + title). The welcome window is titled
# 'Welcome to Unlisted - Unlisted' ('Welcome to VEIL' before D-040); the browser window is any other titled window.
function Get-VeilWindows([int]$ProcId) {
    $list = New-Object System.Collections.Generic.List[object]
    $cb = [VeilTest.W2+EnumProc]{
        param($h, $l)
        $p = [uint32]0
        [void][VeilTest.W2]::GetWindowThreadProcessId($h, [ref]$p)
        if ($p -eq $ProcId -and [VeilTest.W2]::IsWindowVisible($h)) {
            $sb = New-Object System.Text.StringBuilder 256
            [void][VeilTest.W2]::GetWindowTextW($h, $sb, 256)
            $list.Add([pscustomobject]@{ Hwnd = [long]$h; Title = $sb.ToString() })
        }
        return $true
    }
    [void][VeilTest.W2]::EnumWindows($cb, [IntPtr]::Zero)
    return $list
}

# The welcome flow of a test instance as a driver target (usable with Send-VeilClick,
# Send-VeilKey, Save-VeilShot): the browser window while its active tab is unlisted://welcome (veil://welcome before D-040)
# (D-037: the flow is a tab, not a window). $null when it is not shown.
function Get-VeilWelcome([object]$T) {
    $w = Get-VeilWindow $T
    if (-not $w -or ($w.active_url -notlike 'unlisted://welcome*' -and $w.active_url -notlike 'veil://welcome*')) { return $null }
    return $T
}

function Start-VeilTest {
    param(
        [string]$Exe = (Join-Path $env:TEMP 'veil-build2\Unlisted.exe'),
        [string]$Url,
        [string]$Fixture = 'plain',
        [string]$Dir = 'veil-test-profile',
        [string]$Log = 'info,veil_ui=debug,veil_cef=debug',
        # Optional settings.toml content for the fresh profile (e.g. "layout = 'vertical'").
        [string]$Settings,
        # Optional extra files for the fresh test root: relative path -> text (e.g. a filter list
        # under 'filters\qa.txt').
        [hashtable]$Files,
        # Optional folders copied into the fresh test root: relative path -> source folder
        # (e.g. cached translation language packs).
        [hashtable]$Folders
    )
    if (-not $Url) {
        $Url = 'file:///' + ((Join-Path $script:VeilRoot "tests\fixtures\$Fixture.html") -replace '\\', '/')
    }
    $data = Join-Path $env:TEMP $Dir
    if (Test-Path $data) { Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue }
    New-Item -ItemType Directory -Force $data | Out-Null
    if ($Settings) {
        $sdir = Join-Path $data 'Default\veil'
        New-Item -ItemType Directory -Force $sdir | Out-Null
        [IO.File]::WriteAllText((Join-Path $sdir 'settings.toml'), $Settings)
    }
    if ($Files) {
        foreach ($k in $Files.Keys) {
            $f = Join-Path $data $k
            New-Item -ItemType Directory -Force (Split-Path $f -Parent) | Out-Null
            [IO.File]::WriteAllText($f, $Files[$k])
        }
    }
    if ($Folders) {
        foreach ($k in $Folders.Keys) {
            if (Test-Path $Folders[$k]) { Copy-Item -Recurse -Force $Folders[$k] (Join-Path $data $k) }
        }
    }
    $state = Join-Path $data 'ui-state.json'
    $env:VEIL_DISPLAY = 'secondary'; $env:VEIL_DEBUG_NO_ACTIVATE = '1'; $env:VEIL_USER_DATA = $data
    $env:VEIL_START_URLS = $Url; $env:VEIL_LOG = $Log; $env:VEIL_TEST_STATE = $state
    $proc = Start-Process $Exe -PassThru
    # The browser window is the titled window that is not the welcome flow (which may be on top).
    $hwnd = 0
    for ($i = 0; $i -lt 60 -and $hwnd -eq 0; $i++) {
        Start-Sleep -Milliseconds 500
        $w = Get-VeilWindows $proc.Id | Where-Object { $_.Title -and $_.Title -notmatch '^Welcome to (VEIL|Unlisted)( - Unlisted)?$' } | Select-Object -First 1
        if ($w) { $hwnd = $w.Hwnd }
    }
    if ($hwnd -eq 0) { throw 'Unlisted window did not appear' }
    $t = [pscustomobject]@{ Pid = $proc.Id; Hwnd = $hwnd; State = $state; Data = $data }
    Wait-VeilState $t { param($s) $s.windows.PSObject.Properties.Count -ge 1 } -TimeoutMs 15000 | Out-Null
    Start-Sleep -Seconds 2   # first page load
    return $t
}

function Stop-VeilTest([object]$T) {
    [void][VeilTest.W]::PostMessageW([IntPtr]$T.Hwnd, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)  # WM_CLOSE
    try { Wait-Process -Id $T.Pid -Timeout 15 -ErrorAction Stop } catch { }
}

function Get-VeilState([object]$T) {
    for ($i = 0; $i -lt 5; $i++) {
        try { return (Get-Content -Raw -LiteralPath $T.State -ErrorAction Stop | ConvertFrom-Json) } catch { Start-Sleep -Milliseconds 50 }
    }
    return $null
}

# The first (only) window's state.
function Get-VeilWindow([object]$T) {
    $s = Get-VeilState $T
    if (-not $s) { return $null }
    $p = @($s.windows.PSObject.Properties)
    if ($p.Count -eq 0) { return $null }
    $w = $p[0].Value
    $w | Add-Member -NotePropertyName cef_pending -NotePropertyValue $s.cef_pending_menu_callbacks -Force
    return $w
}

function Wait-VeilState([object]$T, [scriptblock]$Cond, [int]$TimeoutMs = 3000) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $s = Get-VeilState $T
        if ($s -and (& $Cond $s)) { return $true }
        Start-Sleep -Milliseconds 50
    }
    return $false
}

# The page of the active tab: the first visible CEF browser window (other tabs' are hidden).
function Get-VeilPageHwnd([object]$T) {
    $cbw = [VeilTest.W]::FindWindowExW([IntPtr]$T.Hwnd, [IntPtr]::Zero, 'CefBrowserWindow', [NullString]::Value)
    $first = $cbw
    while ($cbw -ne [IntPtr]::Zero -and -not [VeilTest.W2]::IsWindowVisible($cbw)) {
        $cbw = [VeilTest.W]::FindWindowExW([IntPtr]$T.Hwnd, $cbw, 'CefBrowserWindow', [NullString]::Value)
    }
    if ($cbw -eq [IntPtr]::Zero) { $cbw = $first }
    $w = [VeilTest.W]::FindWindowExW($cbw, [IntPtr]::Zero, 'Chrome_WidgetWin_1', [NullString]::Value)
    $rw = [VeilTest.W]::FindWindowExW($w, [IntPtr]::Zero, 'Chrome_RenderWidgetHostHWND', [NullString]::Value)
    return [pscustomobject]@{ Host = [long]$cbw; Widget = [long]$w; Render = [long]$rw }
}

function Test-VeilPageEnabled([object]$T) {
    $p = Get-VeilPageHwnd $T
    return [VeilTest.W]::IsWindowEnabled([IntPtr]$p.Host)
}

function Send-VeilMouse([long]$Hwnd, [int]$X, [int]$Y, [switch]$Right) {
    $lp = [IntPtr]([int64](($Y -band 0xFFFF) -shl 16) -bor ($X -band 0xFFFF))
    $down = if ($Right) { 0x204 } else { 0x201 }; $up = if ($Right) { 0x205 } else { 0x202 }
    $mk = if ($Right) { 2 } else { 1 }
    [void][VeilTest.W]::PostMessageW([IntPtr]$Hwnd, 0x200, [IntPtr]0, $lp); Start-Sleep -Milliseconds 40
    [void][VeilTest.W]::PostMessageW([IntPtr]$Hwnd, $down, [IntPtr]$mk, $lp); Start-Sleep -Milliseconds 40
    [void][VeilTest.W]::PostMessageW([IntPtr]$Hwnd, $up, [IntPtr]0, $lp)
}

# Pointer move only (hover states), window client coordinates.
function Send-VeilHover([object]$T, [int]$X, [int]$Y) {
    $lp = [IntPtr]([int64](($Y -band 0xFFFF) -shl 16) -bor ($X -band 0xFFFF))
    [void][VeilTest.W]::PostMessageW([IntPtr]$T.Hwnd, 0x200, [IntPtr]0, $lp)
}

# Click in window client coordinates (chrome, or "outside click" over a disabled page).
function Send-VeilClick([object]$T, [int]$X, [int]$Y, [switch]$Right) { Send-VeilMouse $T.Hwnd $X $Y -Right:$Right }

# Click in page coordinates, delivered to the page's own widget.
function Send-VeilPageClick([object]$T, [int]$X, [int]$Y, [switch]$Right) {
    $p = Get-VeilPageHwnd $T
    Send-VeilMouse $p.Widget $X $Y -Right:$Right
}

# One key chord; -Page sends it to the page's render widget (when the page has focus, the
# browser shortcut path starts there).
function Send-VeilKey([object]$T, [int]$Vk, [switch]$Ctrl, [switch]$Shift, [switch]$Alt, [switch]$Page) {
    $h = if ($Page) { [IntPtr](Get-VeilPageHwnd $T).Render } else { [IntPtr]$T.Hwnd }
    $tid = [VeilTest.W]::GetWindowThreadProcessId($h, [IntPtr]::Zero)
    $me = [VeilTest.W]::GetCurrentThreadId()
    [void][VeilTest.W]::AttachThreadInput($me, $tid, $true)
    $st = New-Object byte[] 256; [void][VeilTest.W]::GetKeyboardState($st); foreach ($k in 0x10,0xA0,0xA1,0x11,0xA2,0xA3,0x12,0xA4,0xA5) { $st[$k] = 0 }   # modifiers leak through the shared input state of attached threads (Shift+Enter = web search): start and end clean
    $orig = $st.Clone()
    if ($Ctrl) { $st[0x11] = 0x80; $st[0xA2] = 0x80 }
    if ($Shift) { $st[0x10] = 0x80; $st[0xA0] = 0x80 }
    if ($Alt) { $st[0x12] = 0x80; $st[0xA4] = 0x80 }
    [void][VeilTest.W]::SetKeyboardState($st)
    $scan = [VeilTest.W]::MapVirtualKeyW([uint32]$Vk, 0)
    $down = [IntPtr]([int64]1 -bor ([int64]$scan -shl 16)); $up = [IntPtr]([int64]1 -bor ([int64]$scan -shl 16) -bor (3L -shl 30))
    $md = if ($Alt) { 0x104 } else { 0x100 }; $mu = if ($Alt) { 0x105 } else { 0x101 }
    [void][VeilTest.W]::PostMessageW($h, $md, [IntPtr]$Vk, $down); Start-Sleep -Milliseconds 150
    [void][VeilTest.W]::PostMessageW($h, $mu, [IntPtr]$Vk, $up); Start-Sleep -Milliseconds 100
    [void][VeilTest.W]::SetKeyboardState($orig)
    [void][VeilTest.W]::AttachThreadInput($me, $tid, $false)
}

function Send-VeilText([object]$T, [string]$Text) {
    foreach ($ch in $Text.ToCharArray()) { [void][VeilTest.W]::PostMessageW([IntPtr]$T.Hwnd, 0x102, [IntPtr][int]$ch, [IntPtr]1); Start-Sleep -Milliseconds 20 }
}

function Save-VeilShot([object]$T, [string]$Path) {
    $r = New-Object VeilTest.W+RECT; [void][VeilTest.W]::GetClientRect([IntPtr]$T.Hwnd, [ref]$r)
    $bmp = New-Object System.Drawing.Bitmap ([Math]::Max(1, $r.R)), ([Math]::Max(1, $r.B))
    $g = [System.Drawing.Graphics]::FromImage($bmp); $dc = $g.GetHdc()
    [void][VeilTest.W]::PrintWindow([IntPtr]$T.Hwnd, $dc, 3)   # client area, full content
    $g.ReleaseHdc($dc); $g.Dispose(); $bmp.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
}

# ---- drag helpers (tab drag and drop, compact mode QA) -------------------------------------------

function Get-VeilLParam([int]$X, [int]$Y) { return [IntPtr]([int64](($Y -band 0xFFFF) -shl 16) -bor ($X -band 0xFFFF)) }

# Pointer move to client (X, Y); -Left reports the left button as held (a drag in progress).
function Send-VeilMove([object]$T, [int]$X, [int]$Y, [switch]$Left) {
    $wp = if ($Left) { [IntPtr]1 } else { [IntPtr]0 }
    [void][VeilTest.W]::PostMessageW([IntPtr]$T.Hwnd, 0x200, $wp, (Get-VeilLParam $X $Y))
}

function Send-VeilButtonDown([object]$T, [int]$X, [int]$Y) {
    [void][VeilTest.W]::PostMessageW([IntPtr]$T.Hwnd, 0x201, [IntPtr]1, (Get-VeilLParam $X $Y))
}

function Send-VeilButtonUp([object]$T, [int]$X, [int]$Y) {
    [void][VeilTest.W]::PostMessageW([IntPtr]$T.Hwnd, 0x202, [IntPtr]0, (Get-VeilLParam $X $Y))
}

# Press at (X0, Y0), move to (X1, Y1) in Steps moves, release (unless -Hold: stays pressed so a
# screenshot can be taken mid-drag; finish with Send-VeilButtonUp).
function Send-VeilDrag([object]$T, [int]$X0, [int]$Y0, [int]$X1, [int]$Y1, [int]$Steps = 12, [int]$StepMs = 30, [switch]$Hold) {
    Send-VeilMove $T $X0 $Y0; Start-Sleep -Milliseconds 40
    Send-VeilButtonDown $T $X0 $Y0; Start-Sleep -Milliseconds 60
    for ($i = 1; $i -le $Steps; $i++) {
        $x = [int]($X0 + ($X1 - $X0) * $i / $Steps); $y = [int]($Y0 + ($Y1 - $Y0) * $i / $Steps)
        Send-VeilMove $T $x $y -Left; Start-Sleep -Milliseconds $StepMs
    }
    if (-not $Hold) { Start-Sleep -Milliseconds 120; Send-VeilButtonUp $T $X1 $Y1 }
}

# Mouse wheel (vertical) at window client coordinates: WM_MOUSEWHEEL = 0x20A, delta in the high
# word (120 = one notch up, -120 down); wheel messages carry screen coordinates.
function Send-VeilWheel([object]$T, [int]$X, [int]$Y, [int]$Delta) {
    Add-Type -Namespace VeilTest -Name W3 -MemberDefinition '[DllImport("user32.dll")] public static extern bool ClientToScreen(System.IntPtr h, ref POINT p); public struct POINT { public int X, Y; }' -ErrorAction SilentlyContinue
    $p = New-Object VeilTest.W3+POINT; $p.X = $X; $p.Y = $Y
    [void][VeilTest.W3]::ClientToScreen([IntPtr]$T.Hwnd, [ref]$p)
    $wp = [IntPtr]([int64](($Delta -band 0xFFFF) -shl 16))
    $lp = [IntPtr]([int64](($p.Y -band 0xFFFF) -shl 16) -bor ($p.X -band 0xFFFF))
    [void][VeilTest.W]::PostMessageW([IntPtr]$T.Hwnd, 0x20A, $wp, $lp)
}
