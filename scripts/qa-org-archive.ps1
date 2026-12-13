# QA driver for the archive page and the sleep / archive timer (D-022). Runtime, second monitor,
# posted messages and PrintWindow of VEIL's own HWND only (see scripts/veil-test.ps1).
#
#   scripts/dev.ps1 cargo build -p veil-desktop --lib --features ui-test-hooks
#   copy %TEMP%\veil-build2 to %TEMP%\veil-build-org-archive, replace Unlisted.dll with target\debug\unlisted.dll
#   powershell -File scripts/qa-org-archive.ps1 [-Exe <Unlisted.exe>] [-Out <dir>] [-Scenario timer|page|light|all]
#
# The timer scenarios use the ui-test-hooks overrides VEIL_TEST_CLOCK_SKEW_SECS (clock the tick
# compares with) and VEIL_TEST_TICK_SECS (tick interval); real builds ignore them.
param(
    [string]$Exe = (Join-Path $env:TEMP 'veil-build-org-archive\Unlisted.exe'),
    [string]$Out = (Join-Path $env:TEMP 'veil-org-archive-shots'),
    [string]$Scenario = 'all'
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'veil-test.ps1')
New-Item -ItemType Directory -Force $Out | Out-Null
# Only web (http/https) tabs are archived: serve tests/fixtures on loopback first, e.g.
#   python -I -m http.server 8765 --bind 127.0.0.1 --directory tests/fixtures
$urls = ('plain', 'links', 'long' | ForEach-Object { "http://127.0.0.1:8765/$_.html" }) -join ','
$base = "onboarding_version = 1`n"

function Wait-Log([object]$T, [string]$Pattern, [int]$TimeoutSec = 30) {
    $log = Join-Path $T.Data 'veil.log'
    for ($i = 0; $i -lt $TimeoutSec * 2; $i++) {
        if ((Test-Path $log) -and (Select-String -Path $log -Pattern $Pattern -Quiet)) { return $true }
        Start-Sleep -Milliseconds 500
    }
    return $false
}

function Open-Route([object]$T, [string]$Url) {
    Send-VeilKey $T 0x4C -Ctrl          # Ctrl+L
    Start-Sleep -Milliseconds 300
    Send-VeilText $T $Url
    Send-VeilKey $T 0x0D                # Enter
    Start-Sleep -Milliseconds 700
}

function Run-Timer {
    Write-Host '== timer: sleep'
    $env:VEIL_TEST_CLOCK_SKEW_SECS = '1860'; $env:VEIL_TEST_TICK_SECS = '3'
    $t = Start-VeilTest -Exe $Exe -Url $urls -Dir 'veil-org-timer' -Settings $base
    $slept = Wait-Log $t 'tab slept' 20
    Write-Host "slept logged: $slept"
    Stop-VeilTest $t
    Select-String -Path (Join-Path $t.Data 'veil.log') -Pattern 'tab slept|tabs archived' | ForEach-Object { $_.Line } | Out-File (Join-Path $Out 'log-sleep.txt')

    Write-Host '== timer: archive'
    $env:VEIL_TEST_CLOCK_SKEW_SECS = '90000'
    $t = Start-VeilTest -Exe $Exe -Url $urls -Dir 'veil-org-timer' -Settings $base
    $arch = Wait-Log $t 'idle tabs archived' 20
    Write-Host "archived logged: $arch"
    Stop-VeilTest $t
    Select-String -Path (Join-Path $t.Data 'veil.log') -Pattern 'tab slept|tabs archived' | ForEach-Object { $_.Line } | Out-File (Join-Path $Out 'log-archive.txt')
    Remove-Item Env:VEIL_TEST_CLOCK_SKEW_SECS, Env:VEIL_TEST_TICK_SECS -ErrorAction SilentlyContinue
}

if ($Scenario -in 'timer', 'all') { Run-Timer }

function Seed([object]$T) {
    $db = Join-Path $T.Data 'Default\veil\veil.db'
    python -I (Join-Path $PSScriptRoot 'qa-org-archive-seed.py') $db
}

function Run-Page([string]$Name, [string]$Theme) {
    Write-Host "== page ($Name)"
    $env:VEIL_TEST_CLOCK_SKEW_SECS = '90000'; $env:VEIL_TEST_TICK_SECS = '3'
    $t = Start-VeilTest -Exe $Exe -Url ('veil://archive,' + $urls) -Dir 'veil-org-page' -Settings ($base + "theme = '$Theme'`n")
    [void](Wait-Log $t 'idle tabs archived' 20)
    Remove-Item Env:VEIL_TEST_CLOCK_SKEW_SECS, Env:VEIL_TEST_TICK_SECS -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 600
    Save-VeilShot $t (Join-Path $Out "$Name-1-fresh.png")
    Seed $t
    Send-VeilClick $t 640 600           # focus the page body, then Ctrl+R reloads its data
    Start-Sleep -Milliseconds 200
    Send-VeilKey $t 0x52 -Ctrl
    Start-Sleep -Milliseconds 800
    Save-VeilShot $t (Join-Path $Out "$Name-2-seeded.png")
    if ($Name -ne 'dark') { return $t }

    # Live search (title + URL), debounced.
    Send-VeilClick $t 995 125
    Start-Sleep -Milliseconds 300
    Send-VeilText $t 'rust'
    Start-Sleep -Milliseconds 600
    Save-VeilShot $t (Join-Path $Out "$Name-3-search.png")
    Send-VeilKey $t 0x1B                # Esc clears the search
    Start-Sleep -Milliseconds 300
    Send-VeilText $t 'zzzz'
    Start-Sleep -Milliseconds 600
    Save-VeilShot $t (Join-Path $Out "$Name-4-nomatch.png")
    Send-VeilKey $t 0x1B
    Start-Sleep -Milliseconds 600
    # Row menu.
    Send-VeilClick $t 640 411 -Right
    Start-Sleep -Milliseconds 500
    Save-VeilShot $t (Join-Path $Out "$Name-5-menu.png")
    Send-VeilClick $t 1000 600          # outside click closes the menu
    Start-Sleep -Milliseconds 300
    # Clear archive asks first.
    Send-VeilClick $t 1200 125
    Start-Sleep -Milliseconds 500
    Save-VeilShot $t (Join-Path $Out "$Name-6-confirm.png")
    Send-VeilKey $t 0x1B                # Esc dismisses the question, nothing is removed
    Start-Sleep -Milliseconds 400
    # Click restores into a foreground tab.
    Send-VeilClick $t 640 411
    Start-Sleep -Milliseconds 1500
    Save-VeilShot $t (Join-Path $Out "$Name-7-restored.png")
    Send-VeilClick $t 70 28             # back to the archive tab: the entry is gone
    Start-Sleep -Milliseconds 800
    Save-VeilShot $t (Join-Path $Out "$Name-8-after-restore.png")
    Send-VeilClick $t 1188 186          # the question is still open: confirm "Clear archive"
    Start-Sleep -Milliseconds 800
    Save-VeilShot $t (Join-Path $Out "$Name-9-cleared.png")
    return $t
}

function Run-Empty([string]$Name, [string]$Tabs) {
    Write-Host "== empty ($Name)"
    $t = Start-VeilTest -Exe $Exe -Url 'veil://archive' -Dir 'veil-org-empty' -Settings ($base + $Tabs)
    Start-Sleep -Milliseconds 800
    Save-VeilShot $t (Join-Path $Out "empty-$Name.png")
    Stop-VeilTest $t
}

if ($Scenario -in 'page', 'all') { $t = Run-Page 'dark' 'obsidian'; Stop-VeilTest $t }
if ($Scenario -in 'light', 'all') { $t = Run-Page 'light' 'porcelain'; Stop-VeilTest $t }
if ($Scenario -in 'empty', 'all') {
    Run-Empty '24h' ''
    Run-Empty 'never' "[tabs]`narchive_after = 'never'`n"
    Run-Empty '7d' "[tabs]`narchive_after = '7d'`n"
}
