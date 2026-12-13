# Spaces QA (D-022 SPC-01). Dot-source:  . scripts/spaces-qa.ps1
# Needs a ui-test-hooks build copied into $env:TEMP\veil-build-org-spaces (Unlisted.dll replaced), see
# scripts/veil-test.ps1. Posted input only, PrintWindow screenshots, own processes only.

. (Join-Path $PSScriptRoot 'veil-test.ps1')
$env:VEIL_TEST_KEEP_HOVER = '1'
$script:SpExe = Join-Path $env:TEMP 'veil-build-org-spaces\Unlisted.exe'
$script:SpOut = Join-Path $env:TEMP 'veil-spaces-shots'
New-Item -ItemType Directory -Force $script:SpOut | Out-Null

# Three seeded spaces with different tints; the third overrides the theme.
$script:SpacesToml = @"

[[spaces]]
id = 1
name = 'Personal'
icon = ''

[[spaces]]
id = 2
name = 'Work'
icon = '$([char]::ConvertFromUtf32(0x1F4BC))'
[spaces.tint]
colors = ['#3B6FD4', '#7B4FD4']
angle = 135
intensity = 70

[[spaces]]
id = 3
name = 'Garden'
icon = '$([char]::ConvertFromUtf32(0x1F331))'
[spaces.tint]
colors = ['#2E9D5B']
angle = 135
intensity = 65
"@

function Start-SpTest([string]$Layout = 'vertical', [string]$Theme = 'obsidian', [double]$Speed = 1.0, [string]$Spaces = $script:SpacesToml, [string]$Fixture = 'long') {
    $s = "onboarding_version = 1`nlayout = '$Layout'`ntheme = '$Theme'`n`n[motion]`nspeed = $Speed`n$Spaces"
    return Start-VeilTest -Exe $script:SpExe -Fixture $Fixture -Dir 'veil-spaces-profile' -Settings $s
}

function Sp-Shot([object]$T, [string]$Name) { Save-VeilShot $T (Join-Path $script:SpOut "$Name.png") }

# Mouse wheel (horizontal) posted to the window: WM_MOUSEHWHEEL = 0x20E, delta in the high word.
function Send-VeilHWheel([object]$T, [int]$X, [int]$Y, [int]$Delta) {
    $wp = [IntPtr]([int64](($Delta -band 0xFFFF) -shl 16))
    # Wheel messages carry screen coordinates.
    $pt = New-Object VeilTest.W+RECT
    Add-Type -Namespace VeilTest -Name W3 -MemberDefinition '[DllImport("user32.dll")] public static extern bool ClientToScreen(System.IntPtr h, ref POINT p); public struct POINT { public int X, Y; }' -ErrorAction SilentlyContinue
    $p = New-Object VeilTest.W3+POINT; $p.X = $X; $p.Y = $Y
    [void][VeilTest.W3]::ClientToScreen([IntPtr]$T.Hwnd, [ref]$p)
    $lp = [IntPtr]([int64](($p.Y -band 0xFFFF) -shl 16) -bor ($p.X -band 0xFFFF))
    [void][VeilTest.W]::PostMessageW([IntPtr]$T.Hwnd, 0x20E, $wp, $lp)
}
