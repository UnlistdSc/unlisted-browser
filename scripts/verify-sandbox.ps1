# Verifies the Chromium sandbox of a running VEIL instance.
# For every Unlisted.exe process: process type (--type=...), token integrity level,
# whether the token is restricted, and whether it runs in an AppContainer.
# Expected: renderer = Untrusted + restricted; gpu = Low/Untrusted + restricted;
#           browser = Medium (unsandboxed broker, by design).
# Exit code 1 if any renderer process is not Untrusted+restricted.
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class VeilTok {
  [DllImport("kernel32.dll", SetLastError=true)] static extern IntPtr OpenProcess(uint a, bool i, int pid);
  [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
  [DllImport("advapi32.dll", SetLastError=true)] static extern bool OpenProcessToken(IntPtr p, uint a, out IntPtr t);
  [DllImport("advapi32.dll", SetLastError=true)] static extern bool GetTokenInformation(IntPtr t, int c, IntPtr buf, int len, out int ret);
  [DllImport("advapi32.dll")] static extern IntPtr GetSidSubAuthority(IntPtr sid, uint n);
  [DllImport("advapi32.dll")] static extern IntPtr GetSidSubAuthorityCount(IntPtr sid);
  [DllImport("advapi32.dll")] static extern bool IsTokenRestricted(IntPtr t);
  static IntPtr Info(IntPtr tok, int cls) {
    int len; GetTokenInformation(tok, cls, IntPtr.Zero, 0, out len);
    if (len == 0) return IntPtr.Zero;
    IntPtr buf = Marshal.AllocHGlobal(len);
    if (!GetTokenInformation(tok, cls, buf, len, out len)) { Marshal.FreeHGlobal(buf); return IntPtr.Zero; }
    return buf;
  }
  // returns "rid|restricted|appcontainer" or error text
  public static string Query(int pid) {
    IntPtr p = OpenProcess(0x1000 /*QUERY_LIMITED_INFORMATION*/, false, pid);
    if (p == IntPtr.Zero) return "ERR open " + Marshal.GetLastWin32Error();
    IntPtr t;
    if (!OpenProcessToken(p, 0x0008 /*TOKEN_QUERY*/, out t)) { CloseHandle(p); return "ERR token " + Marshal.GetLastWin32Error(); }
    IntPtr il = Info(t, 25 /*TokenIntegrityLevel*/);
    uint rid = 0xFFFFFFFF;
    if (il != IntPtr.Zero) {
      IntPtr sid = Marshal.ReadIntPtr(il);
      int n = Marshal.ReadByte(GetSidSubAuthorityCount(sid));
      rid = (uint)Marshal.ReadInt32(GetSidSubAuthority(sid, (uint)(n - 1)));
      Marshal.FreeHGlobal(il);
    }
    bool restricted = IsTokenRestricted(t);
    IntPtr ac = Info(t, 29 /*TokenIsAppContainer*/);
    int isAc = ac == IntPtr.Zero ? 0 : Marshal.ReadInt32(ac);
    if (ac != IntPtr.Zero) Marshal.FreeHGlobal(ac);
    CloseHandle(t); CloseHandle(p);
    return rid + "|" + restricted + "|" + (isAc != 0);
  }
}
'@
$levels = @{ 0 = 'Untrusted'; 4096 = 'Low'; 8192 = 'Medium'; 8448 = 'Medium+'; 12288 = 'High'; 16384 = 'System' }
$procs = Get-CimInstance Win32_Process -Filter "Name='Unlisted.exe'"
if (-not $procs) { Write-Output 'No Unlisted.exe processes running.'; exit 2 }
$bad = 0
$rows = foreach ($p in $procs) {
  $type = if ($p.CommandLine -match '--type=([\w-]+)') { $Matches[1] } else { 'browser' }
  $util = if ($p.CommandLine -match '--utility-sub-type=([\w.]+)') { $Matches[1] } else { '' }
  $q = [VeilTok]::Query([int]$p.ProcessId)
  if ($q -like 'ERR*') { $il = $q; $r = '?'; $ac = '?' }
  else { $rid, $r, $ac = $q -split '\|'; $il = $levels[[int]$rid]; if (-not $il) { $il = "rid=$rid" } }
  if ($type -eq 'renderer' -and -not ($il -eq 'Untrusted' -and $r -eq 'True')) { $bad++ }
  [pscustomobject]@{ PID = $p.ProcessId; Type = $type; Utility = $util; Integrity = $il; Restricted = $r; AppContainer = $ac }
}
$rows | Sort-Object Type | Format-Table -AutoSize | Out-String -Width 200
if ($bad) { Write-Output "FAIL: $bad renderer process(es) not sandboxed"; exit 1 } else { Write-Output 'PASS: all renderer processes are Untrusted + restricted token' }
