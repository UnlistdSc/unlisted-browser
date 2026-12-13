# Unlisted Setup QA driver. Dot-source it:  . scripts/installer-test.ps1
#
# Everything is redirected under a test root (VEIL_INSTALLER_TEST_ROOT): install folder,
# Start menu, desktop, profile and the uninstall keys (HKCU\...\Uninstall\Unlisted-Test, and VEIL-Test for a
# simulated VEIL install, see New-VeilLegacyInstall), so the
# user's real installation is never touched. Windows open on the second monitor without taking focus.
# Input is posted to the setup window only; screenshots use PrintWindow on that HWND.

Add-Type -Namespace SetupTest -Name W -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool PostMessageW(System.IntPtr h, uint m, System.IntPtr w, System.IntPtr l);
[DllImport("user32.dll")] public static extern bool GetClientRect(System.IntPtr h, out RECT r);
[DllImport("user32.dll")] public static extern bool GetWindowRect(System.IntPtr h, out RECT r);
[DllImport("user32.dll")] public static extern bool PrintWindow(System.IntPtr h, System.IntPtr dc, uint flags);
[DllImport("user32.dll")] public static extern uint GetDpiForWindow(System.IntPtr h);
[DllImport("user32.dll")] public static extern System.IntPtr GetForegroundWindow();
[DllImport("user32.dll")] public static extern bool IsWindow(System.IntPtr h);
[DllImport("user32.dll")] public static extern uint MapVirtualKeyW(uint code, uint type);
public struct RECT { public int L, T, R, B; }
'@ -ErrorAction SilentlyContinue
Add-Type -AssemblyName System.Drawing

$script:SetupRoot = Join-Path $env:TEMP 'veil-installer-test'

function Set-SetupTestEnv {
    $env:VEIL_INSTALLER_TEST_ROOT = $script:SetupRoot
    $env:VEIL_DISPLAY = 'secondary'
    $env:VEIL_DEBUG_NO_ACTIVATE = '1'
}

# Starts an installer/uninstaller exe and returns { Pid, Hwnd, Dpi, Scale }.
function Start-Setup([string]$Exe, [string[]]$Arguments = @()) {
    Set-SetupTestEnv
    $fg = [SetupTest.W]::GetForegroundWindow()
    $p = if ($Arguments.Count) { Start-Process $Exe -ArgumentList $Arguments -PassThru } else { Start-Process $Exe -PassThru }
    for ($i = 0; $i -lt 80; $i++) { Start-Sleep -Milliseconds 250; $p.Refresh(); if ($p.MainWindowHandle -ne 0) { break } }
    if ($p.MainWindowHandle -eq 0) { throw 'setup window did not appear' }
    $h = [IntPtr]$p.MainWindowHandle
    $dpi = [SetupTest.W]::GetDpiForWindow($h)
    $t = [pscustomobject]@{ Pid = $p.Id; Hwnd = [long]$h; Dpi = $dpi; Scale = $dpi / 96.0; Process = $p
        FocusKept = ([SetupTest.W]::GetForegroundWindow() -eq $fg) }
    Start-Sleep -Milliseconds 400
    return $t
}

# Finds a new setup window of a process started by someone else (the uninstaller hand-off).
function Find-SetupWindow([string]$ImageLike) {
    for ($i = 0; $i -lt 80; $i++) {
        $p = Get-Process | Where-Object { $_.Path -like $ImageLike -and $_.MainWindowHandle -ne 0 } | Select-Object -First 1
        if ($p) {
            $dpi = [SetupTest.W]::GetDpiForWindow([IntPtr]$p.MainWindowHandle)
            return [pscustomobject]@{ Pid = $p.Id; Hwnd = [long]$p.MainWindowHandle; Dpi = $dpi; Scale = $dpi / 96.0; Process = $p }
        }
        Start-Sleep -Milliseconds 250
    }
    throw "no window for $ImageLike"
}

# Click at DIP coordinates of the 640 x 480 layout.
function Send-SetupClick([object]$T, [double]$X, [double]$Y) {
    $px = [int][Math]::Round($X * $T.Scale); $py = [int][Math]::Round($Y * $T.Scale)
    $lp = [IntPtr]([int64](($py -band 0xFFFF) -shl 16) -bor ($px -band 0xFFFF))
    $h = [IntPtr]$T.Hwnd
    [void][SetupTest.W]::PostMessageW($h, 0x200, [IntPtr]0, $lp); Start-Sleep -Milliseconds 40
    [void][SetupTest.W]::PostMessageW($h, 0x201, [IntPtr]1, $lp); Start-Sleep -Milliseconds 40
    [void][SetupTest.W]::PostMessageW($h, 0x202, [IntPtr]0, $lp); Start-Sleep -Milliseconds 120
}

function Send-SetupHover([object]$T, [double]$X, [double]$Y) {
    $px = [int][Math]::Round($X * $T.Scale); $py = [int][Math]::Round($Y * $T.Scale)
    $lp = [IntPtr]([int64](($py -band 0xFFFF) -shl 16) -bor ($px -band 0xFFFF))
    [void][SetupTest.W]::PostMessageW([IntPtr]$T.Hwnd, 0x200, [IntPtr]0, $lp)
}

# Plain key press (no modifiers) posted to the setup window.
function Send-SetupKey([object]$T, [int]$Vk) {
    $scan = [SetupTest.W]::MapVirtualKeyW([uint32]$Vk, 0)
    $down = [IntPtr]([int64]1 -bor ([int64]$scan -shl 16)); $up = [IntPtr]([int64]1 -bor ([int64]$scan -shl 16) -bor (3L -shl 30))
    [void][SetupTest.W]::PostMessageW([IntPtr]$T.Hwnd, 0x100, [IntPtr]$Vk, $down); Start-Sleep -Milliseconds 60
    [void][SetupTest.W]::PostMessageW([IntPtr]$T.Hwnd, 0x101, [IntPtr]$Vk, $up); Start-Sleep -Milliseconds 120
}

function Save-SetupShot([object]$T, [string]$Path) {
    $r = New-Object SetupTest.W+RECT; [void][SetupTest.W]::GetClientRect([IntPtr]$T.Hwnd, [ref]$r)
    $bmp = New-Object System.Drawing.Bitmap ([Math]::Max(1, $r.R)), ([Math]::Max(1, $r.B))
    $g = [System.Drawing.Graphics]::FromImage($bmp); $dc = $g.GetHdc()
    [void][SetupTest.W]::PrintWindow([IntPtr]$T.Hwnd, $dc, 3)
    $g.ReleaseHdc($dc); $g.Dispose(); $bmp.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
}

function Close-Setup([object]$T) {
    if ([SetupTest.W]::IsWindow([IntPtr]$T.Hwnd)) { [void][SetupTest.W]::PostMessageW([IntPtr]$T.Hwnd, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) }
    try { Wait-Process -Id $T.Pid -Timeout 20 -ErrorAction Stop } catch { }
}

$script:UninstallRoot = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
# Test-mode uninstall entries: Unlisted's, and VEIL's (the browser's old name, D-040).
$script:SetupKey = "$script:UninstallRoot\Unlisted-Test"
$script:LegacyKey = "$script:UninstallRoot\VEIL-Test"

# State of the test root: what exists. Legacy* = a VEIL installation (see New-VeilLegacyInstall).
function Get-SetupTestState {
    $root = $script:SetupRoot
    [pscustomobject]@{
        InstallDir      = Test-Path (Join-Path $root 'Programs\Unlisted\Unlisted.exe')
        StartMenu       = Test-Path (Join-Path $root 'StartMenu\Unlisted (installer test).lnk')
        Desktop         = Test-Path (Join-Path $root 'Desktop\Unlisted (installer test).lnk')
        Key             = Test-Path $script:SetupKey
        Profile         = Test-Path (Join-Path $root 'Unlisted\User Data')
        LegacyDir       = Test-Path (Join-Path $root 'Programs\VEIL')
        LegacyStartMenu = Test-Path (Join-Path $root 'StartMenu\VEIL (installer test).lnk')
        LegacyDesktop   = Test-Path (Join-Path $root 'Desktop\VEIL (installer test).lnk')
        LegacyKey       = Test-Path $script:LegacyKey
        LegacyProfile   = Test-Path (Join-Path $root 'Veil\User Data')
        LegacyAside     = @(Get-ChildItem (Join-Path $root 'Programs') -Directory -Force -Filter '.VEIL-replaced-*' -ErrorAction SilentlyContinue).Count
        TempCopies      = @(Get-ChildItem $env:TEMP -Directory -Filter 'Unlisted-uninstall-*' -ErrorAction SilentlyContinue).Count
    }
}

# Simulates what VEIL Setup (<= 0.4.6) left in test mode: Programs\VEIL with veil.exe (any
# exe works: nothing runs it), the VEIL marker, a few files, both shortcuts, the VEIL-Test
# uninstall entry and a profile in <root>\Veil\User Data (which setup must leave alone).
function New-VeilLegacyInstall([string]$Version = '0.4.6', [string]$ExeSource = "$env:SystemRoot\System32\where.exe") {
    $root = $script:SetupRoot
    $dir = Join-Path $root 'Programs\VEIL'
    New-Item -ItemType Directory -Force (Join-Path $dir 'locales') | Out-Null
    Copy-Item $ExeSource (Join-Path $dir 'veil.exe')
    Set-Content -LiteralPath (Join-Path $dir 'veil.dll') -Value 'dll' -Encoding ascii
    Set-Content -LiteralPath (Join-Path $dir 'locales\en-US.pak') -Value 'pak' -Encoding ascii
    Copy-Item $ExeSource (Join-Path $dir 'uninstall.exe')
    $marker = "; Written by VEIL Setup. The uninstaller only removes folders that contain this file.`r`nproduct=VEIL`r`nversion=$Version`r`ninstalled=20261201`r`n"
    [IO.File]::WriteAllText((Join-Path $dir 'veil-install.ini'), $marker)
    $sh = New-Object -ComObject WScript.Shell
    foreach ($d in 'StartMenu', 'Desktop') {
        New-Item -ItemType Directory -Force (Join-Path $root $d) | Out-Null
        $l = $sh.CreateShortcut((Join-Path $root "$d\VEIL (installer test).lnk"))
        $l.TargetPath = Join-Path $dir 'veil.exe'; $l.WorkingDirectory = $dir; $l.Save()
    }
    New-Item -Force $script:LegacyKey | Out-Null
    New-ItemProperty -Force $script:LegacyKey -Name DisplayName -Value 'VEIL (installer test)' | Out-Null
    New-ItemProperty -Force $script:LegacyKey -Name DisplayVersion -Value $Version | Out-Null
    New-ItemProperty -Force $script:LegacyKey -Name InstallLocation -Value $dir | Out-Null
    New-ItemProperty -Force $script:LegacyKey -Name UninstallString -Value "`"$dir\uninstall.exe`" --uninstall" | Out-Null
    $prof = Join-Path $root 'Veil\User Data\Default\veil'
    New-Item -ItemType Directory -Force $prof | Out-Null
    Set-Content -LiteralPath (Join-Path $prof 'settings.toml') -Value 'kept = true' -Encoding ascii
    return $dir
}

# Removes every artifact a test may have left (only test locations).
function Remove-SetupTestArtifacts {
    Remove-Item -Recurse -Force $script:SetupRoot -ErrorAction SilentlyContinue
    Remove-Item -Recurse -Force $script:SetupKey -ErrorAction SilentlyContinue
    Remove-Item -Recurse -Force $script:LegacyKey -ErrorAction SilentlyContinue
}
