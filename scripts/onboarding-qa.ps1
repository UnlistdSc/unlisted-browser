# QA driver for the first-run welcome flow (D-020). One command per invocation; the session
# (pid + handles) is kept in $env:TEMP\veil-onb-session.json so a step-by-step walk-through
# can be scripted from several calls. Input is posted to VEIL's own windows only; screenshots
# are PrintWindow of VEIL's own HWNDs. The flow is the unlisted://welcome tab of the browser window
# (D-037); coordinates are pixels of that window.
#
#   onboarding-qa.ps1 start [-Exe <Unlisted.exe>] [-Settings <toml>] [-Fake]
#   onboarding-qa.ps1 shot  <name> [-Browser]      # PNG into -OutDir
#   onboarding-qa.ps1 click <x> <y> [-Browser]
#   onboarding-qa.ps1 key   <vk-hex> [-Shift]      # 0x0D enter, 0x1B esc, 0x09 tab, 0x27 right ...
#   onboarding-qa.ps1 state                        # window list + settings.toml of the profile
#   onboarding-qa.ps1 stop
param(
    [Parameter(Mandatory = $true, Position = 0)][string]$Cmd,
    [Parameter(Position = 1)][string]$A,
    [Parameter(Position = 2)][string]$B,
    [Parameter(Position = 3)][string]$C,
    [Parameter(Position = 4)][string]$D,
    [string]$Exe = (Join-Path $env:TEMP 'veil-build-onboarding\Unlisted.exe'),
    [string]$Settings,
    [string]$OutDir = (Join-Path $env:TEMP 'veil-onb-shots'),
    [switch]$Fake, [switch]$Browser, [switch]$Shift, [switch]$Ctrl
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'veil-test.ps1')
$session = Join-Path $env:TEMP 'veil-onb-session.json'
New-Item -ItemType Directory -Force $OutDir | Out-Null

function Load-Session { if (-not (Test-Path $session)) { throw 'no session: run start' }; Get-Content -Raw $session | ConvertFrom-Json }
function Target($t) {
    if ($Browser) { return $t }
    $w = Get-VeilWelcome $t
    if (-not $w) { throw 'welcome window is not open' }
    return $w
}
function Scale($h) {
    $r = New-Object VeilTest.W+RECT; [void][VeilTest.W]::GetClientRect([IntPtr]$h, [ref]$r)
    return [pscustomobject]@{ W = $r.R; H = $r.B }
}

switch ($Cmd) {
    'start' {
        if ($Fake) { $env:VEIL_TEST_IMPORT_FAKE = '1' } else { Remove-Item Env:VEIL_TEST_IMPORT_FAKE -ErrorAction SilentlyContinue }
        $args2 = @{ Exe = $Exe; Fixture = 'plain'; Dir = 'veil-onb-profile' }
        if ($Settings) { $args2.Settings = $Settings }
        $t = Start-VeilTest @args2
        $t | ConvertTo-Json | Set-Content $session
        Start-Sleep -Seconds 2
        $w = Get-VeilWelcome $t
        "started pid=$($t.Pid) browser=$($t.Hwnd) welcome=$(if ($w) { $w.Hwnd } else { 'none' })"
        if ($w) { $s = Scale $w.Hwnd; "welcome client = $($s.W)x$($s.H) px" }
    }
    'shot' {
        $t = Load-Session; $x = Target $t
        $path = Join-Path $OutDir "$A.png"
        Save-VeilShot $x $path
        $path
    }
    'click' {
        $t = Load-Session; $x = Target $t
        $s = Scale $x.Hwnd
        $k = 1.0   # window coordinates (the welcome flow is a tab of the browser window)
        Send-VeilClick $x ([int]([double]$A * $k)) ([int]([double]$B * $k))
        Start-Sleep -Milliseconds 400
    }
    'hover' {
        $t = Load-Session; $x = Target $t
        $s = Scale $x.Hwnd
        $k = 1.0   # window coordinates (the welcome flow is a tab of the browser window)
        Send-VeilHover $x ([int]([double]$A * $k)) ([int]([double]$B * $k))
        Start-Sleep -Milliseconds 300
    }
    'drag' {   # drag <x1> <y1> <x2> <y2>: press at (x1,y1), move with the button held, release
        $t = Load-Session; $x = Target $t
        $s = Scale $x.Hwnd
        $k = 1.0   # window coordinates (the welcome flow is a tab of the browser window)
        $lp = { param($px, $py) [IntPtr]([int64]((([int]$py) -band 0xFFFF) -shl 16) -bor (([int]$px) -band 0xFFFF)) }
        $x1 = [double]$A * $k; $y1 = [double]$B * $k; $x2 = [double]$C * $k; $y2 = [double]$D * $k
        [void][VeilTest.W]::PostMessageW([IntPtr]$x.Hwnd, 0x200, [IntPtr]0, (& $lp $x1 $y1)); Start-Sleep -Milliseconds 60
        [void][VeilTest.W]::PostMessageW([IntPtr]$x.Hwnd, 0x201, [IntPtr]1, (& $lp $x1 $y1)); Start-Sleep -Milliseconds 60
        for ($i = 1; $i -le 12; $i++) {
            $px = $x1 + ($x2 - $x1) * $i / 12; $py = $y1 + ($y2 - $y1) * $i / 12
            [void][VeilTest.W]::PostMessageW([IntPtr]$x.Hwnd, 0x200, [IntPtr]1, (& $lp $px $py)); Start-Sleep -Milliseconds 30
        }
        [void][VeilTest.W]::PostMessageW([IntPtr]$x.Hwnd, 0x202, [IntPtr]0, (& $lp $x2 $y2))
        Start-Sleep -Milliseconds 400
    }
    'text' {
        $t = Load-Session; $x = Target $t
        Send-VeilText $x $A
        Start-Sleep -Milliseconds 300
    }
    'key' {
        $t = Load-Session; $x = Target $t
        Send-VeilKey $x ([Convert]::ToInt32($A, 16)) -Shift:$Shift -Ctrl:$Ctrl
        Start-Sleep -Milliseconds 400
    }
    'state' {
        $t = Load-Session
        Get-VeilWindows $t.Pid | Format-Table -AutoSize | Out-String
        $f = Join-Path $t.Data 'Default\veil\settings.toml'
        if (Test-Path $f) { Get-Content $f } else { 'settings.toml: (none yet)' }
    }
    'stop' {
        $t = Load-Session
        $w = Get-VeilWelcome $t
        if ($w) { [void][VeilTest.W]::PostMessageW([IntPtr]$w.Hwnd, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) }
        Stop-VeilTest $t
        # Only the instance this script started, and only from the private build folder.
        $proc = Get-Process -Id $t.Pid -ErrorAction SilentlyContinue
        if ($proc -and $proc.Path -like (Join-Path $env:TEMP 'veil-build-onboarding\*')) { Stop-Process -Id $t.Pid -Force }
        Remove-Item $session -ErrorAction SilentlyContinue
        'stopped'
    }
    default { throw "unknown command $Cmd" }
}
