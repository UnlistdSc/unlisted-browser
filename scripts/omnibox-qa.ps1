# Address bar paste matrix at runtime (shell UI).
# Isolated test instance (own profile, second monitor, posted input to VEIL's own windows only).
# The user's clipboard text is restored at the end. Enter is pressed only for local targets
# (file://, veil://, localhost): the run makes no network request (live suggestions are off).
# Needs the ui-test-hooks build described in scripts/veil-test.ps1. Run in an STA PowerShell:
#   powershell -NoProfile -STA -File scripts/omnibox-qa.ps1 [-Exe <Unlisted.exe>]
param([string]$Exe = (Join-Path $env:TEMP 'veil-build2\Unlisted.exe'), [string]$Shots = (Join-Path $env:TEMP 'veil-omnibox-qa'))
. (Join-Path $PSScriptRoot 'veil-test.ps1')
Add-Type -AssemblyName System.Windows.Forms
New-Item -ItemType Directory -Force $Shots | Out-Null
$sp = $Shots
$fx = 'file:///' + ((Join-Path $script:VeilRoot 'tests\fixtures') -replace '\\', '/')
$saved = if ([System.Windows.Forms.Clipboard]::ContainsText()) { [System.Windows.Forms.Clipboard]::GetText() } else { $null }
$t = Start-VeilTest -Exe $Exe -Fixture plain -Settings "onboarding_version = 1`nsearch_suggestions = false"
function Clip($s) { for ($k = 0; $k -lt 10; $k++) { try { [System.Windows.Forms.Clipboard]::SetText($s); return } catch { Start-Sleep -Milliseconds 100 } }; throw "clipboard busy" }
function W { Get-VeilWindow $t }
$VK_V = 0x56; $VK_ENTER = 0x0D; $VK_ESC = 0x1B
$res = New-Object System.Collections.Generic.List[object]
function Check($id, [bool]$ok, $detail) { $res.Add([pscustomobject]@{ Id = $id; Result = $(if ($ok) { 'PASS' } else { 'FAIL' }); Detail = $detail }) }
function Row0 { $w = W; @($w.omni_rows)[0] }
function Rows { $w = W; @($w.omni_rows) -join ' | ' }
function NewTab { Send-VeilClick $t 64 55; Start-Sleep -Milliseconds 900 }
function FocusBar { for ($k = 0; $k -lt 3; $k++) { Send-VeilClick $t 740 20; if (Wait-VeilState $t { param($s) @($s.windows.PSObject.Properties)[0].Value.focus -eq "address_bar" } -TimeoutMs 1500) { break } }; Start-Sleep -Milliseconds 150 }
function PasteInto($s) { Clip $s; Send-VeilKey $t $VK_V -Ctrl; Start-Sleep -Milliseconds 350 }
function Esc2 { for ($k = 0; $k -lt 4; $k++) { Send-VeilKey $t $VK_ESC; if (Wait-VeilState $t { param($s) $w = @($s.windows.PSObject.Properties)[0].Value; $w.focus -ne "address_bar" -and @($w.overlays).Count -eq 0 } -TimeoutMs 800) { break } }; Start-Sleep -Milliseconds 150 }

try {
    # Focus sync (hypothesis 2): a click on the bar must move the focus model off the page.
    Send-VeilPageClick $t 300 300; Start-Sleep -Milliseconds 300
    FocusBar
    $w = W; Check 'F1 click bar -> model Omnibox' ($w.focus -eq 'address_bar' -and $w.focus_region -eq 'Omnibox') "focus=$($w.focus) region=$($w.focus_region)"
    Esc2

    # Rows only (no Enter: these would reach the network).
    $cases = @(
        @('M1', 'https://github.com/rust-lang/rust', 'https://github.com/rust-lang/rust', 'Open github.com/rust-lang/rust'),
        @('M2', "  github.com/rust-lang/rust`n", 'github.com/rust-lang/rust', 'Open github.com/rust-lang/rust'),
        @('M3', '"https://example.com"', 'https://example.com', 'Open example.com'),
        @('M5', '192.168.1.1:8080/admin', '192.168.1.1:8080/admin', 'Open 192.168.1.1:8080/admin'),
        @('M8', 'come fare la pasta', 'come fare la pasta', 'Search *come fare la pasta* with DuckDuckGo'),
        @('M9', 'example', 'example', 'Search *example* with DuckDuckGo')
    )
    foreach ($c in $cases) {
        FocusBar; PasteInto $c[1]
        $w = W
        Check "$($c[0]) paste live" ($w.address_text -eq $c[2] -and (Row0) -like $c[3]) "addr='$($w.address_text)' rows=$(Rows)"
        Esc2
    }
    FocusBar; PasteInto 'example'
    Check 'M9b second row' (@((W).omni_rows)[1] -eq 'Open example.com') "rows=$(Rows)"
    Save-VeilShot $t "$sp\m9-example-live.png"
    Esc2

    # Enter on local targets, live page.
    FocusBar; PasteInto 'localhost:3000'
    Check 'M4 row' ((Row0) -eq 'Open localhost:3000') "rows=$(Rows)"
    Send-VeilKey $t $VK_ENTER; Start-Sleep -Milliseconds 1500
    $w = W; Check 'M4 enter' ($w.active_url -eq 'http://localhost:3000/') "url=$($w.active_url) page=$($w.page)"

    FocusBar; PasteInto "$fx/links.html"
    Send-VeilKey $t $VK_ENTER; Start-Sleep -Milliseconds 1200
    $w = W; Check 'M6 file live' ($w.active_url -eq "$fx/links.html") "url=$($w.active_url)"

    FocusBar; PasteInto " veil://settings`r`n"
    Check 'M7 row' ((Row0) -match '^Open (unlisted|veil)://settings$') "rows=$(Rows)"
    Send-VeilKey $t $VK_ENTER; Start-Sleep -Milliseconds 1200
    $w = W; Check 'M7 veil:// live' ($w.page -eq 'internal' -and $w.active_url -match '^(unlisted|veil)://settings') "url=$($w.active_url) page=$($w.page)"

    # New tab page: one field, focused, right-click menu, paste, Enter.
    NewTab
    # Since 0.4.1 (D-027) the Home page's own search field takes focus on a new tab.
    $w = W; Check 'N1 new tab focuses the search field' ($w.page -eq 'new_tab' -and $w.focus_region -eq 'NewTabField') "page=$($w.page) focus=$($w.focus) region=$($w.focus_region)"
    Save-VeilShot $t "$sp\ntp.png"
    Send-VeilClick $t 740 20 -Right; Start-Sleep -Milliseconds 400
    $w = W; Check 'N2 right-click bar on NTP opens menu' (@($w.overlays | ? { $_.kind -eq 'menu' }).Count -eq 1) "overlays=$(@($w.overlays | % { $_.kind }) -join ',')"
    Save-VeilShot $t "$sp\ntp-menu.png"
    Send-VeilKey $t $VK_ESC; Start-Sleep -Milliseconds 300
    FocusBar; PasteInto "`"$fx/editable.html`""
    $w = W; Check 'N3 paste quoted on NTP' ($w.address_text -eq "$fx/editable.html") "addr='$($w.address_text)'"
    Send-VeilKey $t $VK_ENTER; Start-Sleep -Milliseconds 1200
    $w = W; Check 'N3 enter on NTP' ($w.active_url -eq "$fx/editable.html" -and $w.page -eq 'live') "url=$($w.active_url)"

    # Ctrl+Shift+V paste and go (NTP).
    NewTab
    Clip "<$fx/clicks.html>"
    Send-VeilKey $t $VK_V -Ctrl -Shift; Start-Sleep -Milliseconds 1200
    $w = W; Check 'P1 ctrl+shift+v' ($w.active_url -eq "$fx/clicks.html") "url=$($w.active_url) page=$($w.page)"

    # Alt+Enter opens in a new tab.
    $before = (W).tabs
    FocusBar; PasteInto "$fx/long.html"
    Send-VeilKey $t $VK_ENTER -Alt; Start-Sleep -Milliseconds 1200
    $w = W; Check 'A1 alt+enter new tab' ($w.tabs -eq $before + 1 -and $w.active_url -eq "$fx/long.html") "tabs $before->$($w.tabs) url=$($w.active_url)"

    # Arrow navigation keeps row 0 reachable; Enter on row 0 = the typed text.
    FocusBar; PasteInto "$fx/plain.html"
    Send-VeilKey $t 0x28; Start-Sleep -Milliseconds 150; Send-VeilKey $t 0x26; Start-Sleep -Milliseconds 150
    Send-VeilKey $t $VK_ENTER; Start-Sleep -Milliseconds 1200
    $w = W; Check 'K1 down/up/enter' ($w.active_url -eq "$fx/plain.html") "url=$($w.active_url)"
} finally {
    Stop-VeilTest $t
    if ($saved) { [System.Windows.Forms.Clipboard]::SetText($saved) } else { [System.Windows.Forms.Clipboard]::Clear() }
}
$res | Format-Table -AutoSize -Wrap | Out-String -Width 220
