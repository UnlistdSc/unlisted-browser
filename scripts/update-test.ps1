# Update-flow QA helpers (D-021). Dot-source after veil-test.ps1:
#   . scripts/veil-test.ps1; . scripts/update-test.ps1
# Everything stays inside VEIL's own process: windows are found by owning PID (the instance
# started by Start-VeilTest) and captured with PrintWindow on their own HWND.

Add-Type -Namespace VeilUpd -Name W -MemberDefinition @'
public struct RECT { public int L, T, R, B; }
public delegate bool EnumProc(System.IntPtr h, System.IntPtr l);
[System.Runtime.InteropServices.DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, System.IntPtr l);
[System.Runtime.InteropServices.DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(System.IntPtr h, out uint pid);
[System.Runtime.InteropServices.DllImport("user32.dll")] public static extern bool IsWindowVisible(System.IntPtr h);
[System.Runtime.InteropServices.DllImport("user32.dll")] public static extern bool GetWindowRect(System.IntPtr h, out RECT r);
[System.Runtime.InteropServices.DllImport("user32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)] public static extern int GetClassNameW(System.IntPtr h, System.Text.StringBuilder s, int n);
[System.Runtime.InteropServices.DllImport("user32.dll")] public static extern System.IntPtr GetWindow(System.IntPtr h, uint cmd);
'@ -ErrorAction SilentlyContinue

# Visible top-level windows of a process: @{ Hwnd; Owner; L; T; R; B; Class }
function Get-VeilTopWindows([int]$ProcessId) {
    $list = New-Object System.Collections.ArrayList
    $cb = [VeilUpd.W+EnumProc]{
        param($h, $l)
        $p = 0; [void][VeilUpd.W]::GetWindowThreadProcessId($h, [ref]$p)
        if ($p -eq $ProcessId -and [VeilUpd.W]::IsWindowVisible($h)) {
            $r = New-Object VeilUpd.W+RECT; [void][VeilUpd.W]::GetWindowRect($h, [ref]$r)
            $sb = New-Object System.Text.StringBuilder 128; [void][VeilUpd.W]::GetClassNameW($h, $sb, 128)
            [void]$list.Add([pscustomobject]@{ Hwnd = [long]$h; Owner = [long][VeilUpd.W]::GetWindow($h, 4); L = $r.L; T = $r.T; R = $r.R; B = $r.B; Class = $sb.ToString() })
        }
        return $true
    }
    [void][VeilUpd.W]::EnumWindows($cb, [IntPtr]::Zero)
    return $list
}

# The update card: a visible owned top-level window of the instance, 340 DIP wide.
function Get-VeilUpdateCard([object]$T) {
    Get-VeilTopWindows $T.Pid | Where-Object { $_.Owner -ne 0 -and ($_.R - $_.L) -ge 300 -and ($_.R - $_.L) -le 520 -and ($_.B - $_.T) -le 260 } | Select-Object -First 1
}

function Wait-VeilUpdateCard([object]$T, [int]$TimeoutMs = 30000) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $c = Get-VeilUpdateCard $T
        if ($c) { return $c }
        Start-Sleep -Milliseconds 300
    }
    return $null
}

function Save-VeilCardShot([object]$Card, [string]$Path) {
    Save-VeilShot ([pscustomobject]@{ Hwnd = $Card.Hwnd }) $Path
}
