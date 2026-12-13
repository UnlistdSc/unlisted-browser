# New tab page customization (D-035) at runtime: the Customize dialog and its sections, plain
# colour and gradient backgrounds, hiding the background, the clock format, the engines offered
# by the search field and its engine menu, the top sites (removing a site, restoring, two rows,
# favourites), hiding the search field, the clock and the cards, Escape and a click outside.
# Isolated test root, second monitor, posted input to VEIL's own windows only. The only network
# traffic is to a local test server started by this script (loopback). Nothing is searched
# (that would contact a search engine): the engine choice is checked in the settings.
# Needs the ui-test-hooks build described in scripts/veil-test.ps1:
#   powershell -NoProfile -File scripts/ntp-qa.ps1 [-Exe <Unlisted.exe>]
param([string]$Exe = (Join-Path $env:TEMP 'veil-build2\Unlisted.exe'), [string]$Shots = (Join-Path $env:TEMP 'veil-ntp-qa'), [int]$Port = 47615)
. (Join-Path $PSScriptRoot 'veil-test.ps1')
New-Item -ItemType Directory -Force $Shots | Out-Null
$settings = "onboarding_version = 2`nsearch_suggestions = false`n[appearance]`nauto_hide = 'off'"

$res = New-Object System.Collections.Generic.List[object]
function Check($id, [bool]$ok, $detail) { $res.Add([pscustomobject]@{ Id = $id; Result = $(if ($ok) { 'PASS' } else { 'FAIL' }); Detail = $detail }) }
function W { Get-VeilWindow $t }
function Dump { Get-VeilState $t }
function Until([scriptblock]$Cond, [int]$Ms = 10000) { $sw = [Diagnostics.Stopwatch]::StartNew(); while ($sw.ElapsedMilliseconds -lt $Ms) { if (& $Cond) { return $true }; Start-Sleep -Milliseconds 200 }; return $false }
function Pt($r, $s) { return @([int](($r[0] + $r[2] / 2) * $s), [int](($r[1] + $r[3] / 2) * $s)) }
function Probe([string]$name) { return (W).customize.rects.$name }
# Scrolls the dialog until the element is inside it (below the header).
function Reveal([string]$name) {
    for ($i = 0; $i -lt 12; $i++) {
        $d = Probe 'ntp-cz'; $r = Probe $name
        if (-not $d -or -not $r) { return }
        $top = $d[1] + 56; $bottom = $d[1] + $d[3] - 8
        if ($r[1] -ge $top -and $r[1] + $r[3] -le $bottom) { return }
        $delta = if ($r[1] + $r[3] -gt $bottom) { -120 } else { 120 }
        $s = (W).scale
        Send-VeilWheel $t ([int](($d[0] + $d[2] - 100) * $s)) ([int](($d[1] + $d[3] / 2) * $s)) $delta
        Start-Sleep -Milliseconds 250
    }
}
function ClickProbe([string]$name) {
    if ($name -notlike 'ntp-cz*') { Reveal $name }
    $r = Probe $name
    if (-not $r) { throw "no probe '$name'" }
    $p = Pt $r (W).scale; Send-VeilClick $t $p[0] $p[1]; Start-Sleep -Milliseconds 500
}
function SettingsText { Get-Content -Raw (Join-Path $t.Data 'Default\veil\settings.toml') -ErrorAction SilentlyContinue }
function Setting([string]$pattern) { return Until { (SettingsText) -match $pattern } 4000 }
function Open([string]$url) {
    Start-Process $Exe -ArgumentList $url | Out-Null
    Start-Sleep -Milliseconds 800
    Until { (W).active_url -like "$url*" } 8000 | Out-Null
}
# The sidebar's New tab row (posted keys do not reliably reach a tab opened by a second launch).
function NewTab {
    Until { Probe 'new-tab-row' } 4000 | Out-Null
    ClickProbe 'new-tab-row'
    Until { (W).active_url -match '^(unlisted|veil)://newtab' -and (Probe 'ntp-customize') } 6000 | Out-Null
}
function Section([string]$slug) { ClickProbe "ntp-cz-$slug" }
function Activate { [void][VeilTest.W]::PostMessageW([IntPtr]$t.Hwnd, 0x0006, [IntPtr]1, [IntPtr]::Zero); Start-Sleep -Milliseconds 300 }
function OpenDialog { if (-not (Probe 'ntp-cz')) { ClickProbe 'ntp-customize'; Until { Probe 'ntp-cz' } 3000 | Out-Null } }

# Local test server: one page at any path (own process, stopped at the end).
$serverCode = {
    $l = New-Object Net.Sockets.TcpListener([Net.IPAddress]::Loopback, [int]$env:VEIL_QA_PORT); $l.Start()
    while ($true) {
        $c = $l.AcceptTcpClient(); $c.ReceiveTimeout = 1500
        try {
            $s = $c.GetStream(); $r = New-Object IO.StreamReader($s)
            $line = $r.ReadLine(); while (($hd = $r.ReadLine()) -ne '' -and $hd -ne $null) { }
            $body = "<!doctype html><meta charset=utf-8><title>QA page</title><p>QA"
            $resp = "HTTP/1.1 200 OK`r`nContent-Type: text/html`r`nCache-Control: no-store`r`nContent-Length: $($body.Length)`r`nConnection: close`r`n`r`n$body"
            $b = [Text.Encoding]::ASCII.GetBytes($resp); $s.Write($b, 0, $b.Length)
        } catch { } finally { $c.Close() }
    }
}
$env:VEIL_QA_PORT = $Port
$enc = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($serverCode.ToString()))
$server = Start-Process powershell -ArgumentList '-NoProfile', '-EncodedCommand', $enc -WindowStyle Hidden -PassThru
Start-Sleep -Seconds 2
$siteA = "http://localhost:$Port/a"
$siteB = "http://127.0.0.1:$Port/b"

$t = Start-VeilTest -Exe $Exe -Url $siteA -Settings $settings -Dir 'veil-ntp-qa-profile'
try {
    Open $siteB
    Start-Sleep -Seconds 1
    NewTab
    # History is read when the page is shown: the tiles appear shortly after.
    Until { (Probe 'ntp-site-0') -and (Probe 'ntp-site-1') } 8000 | Out-Null
    $d = (W).customize
    Check 'N1 Home page parts' ($d.rects.'ntp-clock' -and $d.rects.'ntp-field' -and $d.rects.'ntp-site-0' -and $d.rects.'ntp-site-1' -and $d.rects.'ntp-customize') "clock=$([bool]$d.rects.'ntp-clock') field=$([bool]$d.rects.'ntp-field') sites=$([bool]$d.rects.'ntp-site-0'),$([bool]$d.rects.'ntp-site-1')"
    Save-VeilShot $t (Join-Path $Shots 'n1-home.png')

    # N2 the dialog opens on Background with its sections.
    OpenDialog
    $d = (W).customize
    $sections = @('background', 'search', 'top-sites', 'clock', 'cards') | Where-Object { $d.rects."ntp-cz-$_" }
    Check 'N2 Customize dialog' ($d.rects.'ntp-cz' -and $sections.Count -eq 5 -and $d.rects.'ntp-bg-show' -and $d.rects.'ntp-color-0' -and $d.rects.'ntp-gradient-0' -and $d.rects.'ntp-bg-daily') "sections=$($sections.Count)"
    Save-VeilShot $t (Join-Path $Shots 'n2-dialog.png')

    # N3 plain colour, then a gradient.
    ClickProbe 'ntp-color-2'
    $okColor = (Setting "background = `"color`"") -and ((SettingsText) -match 'color = "#3b2a4a"')
    Save-VeilShot $t (Join-Path $Shots 'n3-colour.png')
    ClickProbe 'ntp-gradient-2'
    $okGrad = (Setting "background = `"gradient`"") -and ((SettingsText) -match 'gradient = 2')
    Save-VeilShot $t (Join-Path $Shots 'n3-gradient.png')
    Check 'N3 colour and gradient' ($okColor -and $okGrad) "colour=$okColor gradient=$okGrad"

    # N4 hiding the background keeps the choice.
    ClickProbe 'ntp-bg-show'
    $off = Setting 'show_background = false'
    $kept = (SettingsText) -match "background = `"gradient`""
    $noTiles = -not (Probe 'ntp-color-0')
    ClickProbe 'ntp-bg-show'
    $on = Setting 'show_background = true'
    Check 'N4 show background' ($off -and $kept -and $noTiles -and $on) "off=$off kept=$kept hidden-options=$noTiles on=$on"

    # N5 clock format.
    Section 'clock'
    ClickProbe 'ntp-clock-12'
    $h12 = Setting 'clock_format = "12h"'
    Save-VeilShot $t (Join-Path $Shots 'n5-clock12.png')
    ClickProbe 'ntp-clock-24'
    $h24 = Setting 'clock_format = "24h"'
    Check 'N5 clock format' ($h12 -and $h24) "12h=$h12 24h=$h24"

    # N6 engines offered by the field, and its engine menu.
    Section 'search'
    ClickProbe 'ntp-engine-google'
    $offered = Setting 'search_engines = \["google"\]'
    Activate
    Send-VeilKey $t 0x1B
    $closed = Until { -not (Probe 'ntp-cz') } 3000
    Until { Probe 'ntp-engine' } 3000 | Out-Null
    ClickProbe 'ntp-engine'
    $menu = Until { (Probe 'ntp-engine-0') -and (Probe 'ntp-engine-1') } 3000
    Save-VeilShot $t (Join-Path $Shots 'n6-engines.png')
    ClickProbe 'ntp-engine-1'
    $picked = Setting 'search_engine = "google"'
    $menuGone = Until { -not (Probe 'ntp-engine-1') } 3000
    Check 'N6 field engines' ($offered -and $closed -and $menu -and $picked -and $menuGone) "offered=$offered esc=$closed menu=$menu picked=$picked closed=$menuGone"

    # N7 removing a site from the tiles, then restoring it.
    $before = @(0..7 | Where-Object { Probe "ntp-site-$_" }).Count
    ClickProbe 'ntp-site-remove-0'
    $hidden = Setting 'hidden_sites = \[".+"\]'
    $after = 0; Until { $script:after = @(0..7 | Where-Object { Probe "ntp-site-$_" }).Count; $script:after -eq $before - 1 } 3000 | Out-Null
    OpenDialog
    Section 'top-sites'
    ClickProbe 'ntp-sites-restore'
    $restored = Setting 'hidden_sites = \[\]'
    Check 'N7 remove and restore a site' ($before -ge 2 -and $hidden -and $after -eq $before - 1 -and $restored) "before=$before after=$after hidden=$hidden restored=$restored"

    # N8 two rows, favourites (no bookmarks: the hint), back to most visited.
    ClickProbe 'ntp-sites-rows-2'
    $rows = Setting 'top_site_rows = 2'
    ClickProbe 'ntp-sites-favorites'
    $fav = Setting 'top_sites = "favorites"'
    $noSites = Until { -not (Probe 'ntp-site-0') } 3000
    ClickProbe 'ntp-sites-frequent'
    $freq = Setting 'top_sites = "frequent"'
    $back = Until { Probe 'ntp-site-0' } 3000
    Check 'N8 rows and favourites' ($rows -and $fav -and $noSites -and $freq -and $back) "rows=$rows fav=$fav empty=$noSites frequent=$freq back=$back"

    # N9 hiding the parts of the page.
    ClickProbe 'ntp-sites-show'
    Section 'search'; ClickProbe 'ntp-search-show'
    Section 'clock'; ClickProbe 'ntp-clock-show'
    Section 'cards'
    $stats = [bool](Probe 'ntp-cards-stats')
    ClickProbe 'ntp-cards-stats'
    $saved = (Setting 'show_top_sites = false') -and (Setting 'show_search = false') -and (Setting 'home_clock = false') -and (Setting 'show_stats = false')
    $d = (W).customize
    $gone = -not ($d.rects.'ntp-clock' -or $d.rects.'ntp-field' -or $d.rects.'ntp-site-0' -or $d.rects.'ntp-stats')
    Save-VeilShot $t (Join-Path $Shots 'n9-hidden.png')
    Check 'N9 hide every part' ($stats -and $saved -and $gone) "saved=$saved gone=$gone"

    # N10 a click outside closes the dialog; the parts come back.
    $w = W; $r = Probe 'ntp-cz'
    Send-VeilClick $t ([int](($r[0] - 12) * $w.scale)) ([int](($r[1] + 20) * $w.scale))
    $outside = Until { -not (Probe 'ntp-cz') } 3000
    OpenDialog
    Section 'cards'; ClickProbe 'ntp-cards-stats'
    Section 'clock'; ClickProbe 'ntp-clock-show'
    Section 'search'; ClickProbe 'ntp-search-show'
    Section 'top-sites'; ClickProbe 'ntp-sites-show'
    ClickProbe 'ntp-cz-close'
    $closeBtn = Until { -not (Probe 'ntp-cz') } 3000
    $parts = Until { $d = (W).customize; $d.rects.'ntp-clock' -and $d.rects.'ntp-field' -and $d.rects.'ntp-site-0' -and $d.rects.'ntp-stats' } 4000
    Save-VeilShot $t (Join-Path $Shots 'n10-final.png')
    Check 'N10 close by click outside / button' ($outside -and $closeBtn -and $parts) "outside=$outside button=$closeBtn parts=$parts"
}
catch { Check "ERROR" $false $_.Exception.Message }
finally {
    Stop-VeilTest $t
    if ($server -and -not $server.HasExited) { Stop-Process -Id $server.Id -Force -ErrorAction SilentlyContinue }
}
$res | Format-Table -AutoSize | Out-String -Width 220
$fail = @($res | Where-Object Result -ne 'PASS').Count
"$($res.Count - $fail)/$($res.Count) PASS"
