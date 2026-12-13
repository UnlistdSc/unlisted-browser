# Non-intrusive test harness for a running VEIL instance. Uses posted window
# messages (never global SendInput), so it does not disturb the user's foreground app.
# Usage:  . scripts/probe.ps1 ; Get-VeilGeometry ; Invoke-VeilClick 400 20 ; Close-Veil
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Text; using System.Collections.Generic;
public static class VeilProbe {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr p, EnumProc cb, IntPtr l);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr h, ref POINT p);
  [DllImport("user32.dll")] static extern IntPtr GetParent(IntPtr h);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  public static List<string> Geometry(IntPtr top) {
    var o = new List<string>(); RECT r; POINT p = new POINT();
    GetWindowRect(top, out r); o.Add("window " + r.L+","+r.T+" "+(r.R-r.L)+"x"+(r.B-r.T) + " dpi=" + GetDpiForWindow(top));
    GetClientRect(top, out r); ClientToScreen(top, ref p); o.Add("client " + p.X+","+p.Y+" "+r.R+"x"+r.B);
    EnumChildWindows(top, (h, l) => { if (GetParent(h) != top) return true; var sb = new StringBuilder(128); GetClassName(h, sb, 128); RECT c; GetWindowRect(h, out c);
      o.Add("child " + sb + " visible=" + IsWindowVisible(h) + " " + (c.L-p.X)+","+(c.T-p.Y)+" "+(c.R-c.L)+"x"+(c.B-c.T)); return true; }, IntPtr.Zero);
    return o;
  }
  public static void Click(IntPtr h, int x, int y) {
    IntPtr lp = (IntPtr)((y << 16) | (x & 0xFFFF));
    PostMessageW(h, 0x0200, IntPtr.Zero, lp); System.Threading.Thread.Sleep(60);
    PostMessageW(h, 0x0201, (IntPtr)1, lp);   System.Threading.Thread.Sleep(60);
    PostMessageW(h, 0x0202, IntPtr.Zero, lp);
  }
}
'@
function Get-VeilWindow { (Get-Process Unlisted -ErrorAction Stop | Where-Object MainWindowHandle -ne 0 | Select-Object -First 1).MainWindowHandle }
function Get-VeilGeometry { [VeilProbe]::Geometry((Get-VeilWindow)) }
function Invoke-VeilClick([int]$X, [int]$Y) { [VeilProbe]::Click((Get-VeilWindow), $X, $Y); Start-Sleep -Milliseconds 700 }
function Close-Veil { [VeilProbe]::PostMessageW((Get-VeilWindow), 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null } # WM_CLOSE
function Get-VeilProcessCount { @(Get-Process Unlisted -ErrorAction SilentlyContinue).Count }
