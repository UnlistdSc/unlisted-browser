# Organisation QA (compact mode, tab drag and drop, copy URL). Dot-source:  . scripts/org-qa.ps1
# Needs a ui-test-hooks build copied into $env:TEMP\veil-build-org-ui (Unlisted.dll replaced), see
# scripts/veil-test.ps1. Keeps posted pointer moves hovered (VEIL_TEST_KEEP_HOVER).

. (Join-Path $PSScriptRoot 'veil-test.ps1')
$env:VEIL_TEST_KEEP_HOVER = '1'
$script:OrgExe = Join-Path $env:TEMP 'veil-build-org-ui\Unlisted.exe'
$script:OrgOut = Join-Path $env:TEMP 'veil-org-shots'
New-Item -ItemType Directory -Force $script:OrgOut | Out-Null

function Start-OrgTest([string]$Layout = 'vertical', [string]$Hide = 'all', [string]$Theme = 'obsidian', [double]$Speed = 1.0, [string]$Extra = '', [string]$Fixture = 'long') {
    $s = "onboarding_version = 1`nlayout = '$Layout'`ntheme = '$Theme'`n$Extra`n[appearance]`nauto_hide = '$Hide'`nreveal_delay_ms = 120`n[motion]`nspeed = $Speed`nlayout_speed = 0.5`n"
    return Start-VeilTest -Exe $script:OrgExe -Fixture $Fixture -Dir 'veil-org-profile' -Settings $s
}

function Shot([object]$T, [string]$Name) { Save-VeilShot $T (Join-Path $script:OrgOut "$Name.png") }
function Org-State([object]$T) { $w = Get-VeilWindow $T; return $w }

# Re-attach to the running test instance started from $script:OrgExe (own process only).
function Get-OrgT {
    foreach ($p in @(Get-Process Unlisted -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $script:OrgExe })) {
        $w = Get-VeilWindows $p.Id | Where-Object { $_.Title } | Select-Object -First 1
        if ($w) {
            $data = Join-Path $env:TEMP 'veil-org-profile'
            return [pscustomobject]@{ Pid = $p.Id; Hwnd = $w.Hwnd; State = (Join-Path $data 'ui-state.json'); Data = $data }
        }
    }
    throw 'no org test instance'
}
