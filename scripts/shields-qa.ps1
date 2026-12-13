# Shields (D-033, D-034) at runtime: network blocking at the Standard and Aggressive levels,
# element hiding (site-specific and generic rules), script and cookie blocking per site,
# fingerprinting protection (canvas readout differs per site, stable on reload, native-looking
# functions), Shields down, the HTTPS upgrade with its fallback, the toolbar badge, the panel
# (drop-downs, blocked list, Filter lists button), "Forget me when I close this site", turning a
# filter list off in Settings and custom filter rules.
# Isolated test root (VEIL_USER_DATA) with a QA filter list, second monitor, posted input to
# VEIL's own windows only. The only network traffic is to a local test server started by this
# script (pages on localhost / 127.0.0.1 / qa.localhost, all loopback).
# Needs the ui-test-hooks build described in scripts/veil-test.ps1:
#   powershell -NoProfile -File scripts/shields-qa.ps1 [-Exe <Unlisted.exe>]
param([string]$Exe = (Join-Path $env:TEMP 'veil-build2\Unlisted.exe'), [string]$Shots = (Join-Path $env:TEMP 'veil-shields-qa'), [int]$Port = 47614)
. (Join-Path $PSScriptRoot 'veil-test.ps1')
New-Item -ItemType Directory -Force $Shots | Out-Null
$settings = "onboarding_version = 2`nsearch_suggestions = false`n[appearance]`nauto_hide = 'off'`n[privacy.shields]`ncustom_filters = ['localhost##.qa-custom']"
$list = "! VEIL Shields QA list`n/qa-tracker.js`nlocalhost##.qa-ad-specific`n##.qa-generic-ad`n"

$res = New-Object System.Collections.Generic.List[object]
function Check($id, [bool]$ok, $detail) { $res.Add([pscustomobject]@{ Id = $id; Result = $(if ($ok) { 'PASS' } else { 'FAIL' }); Detail = $detail }) }
function W { Get-VeilWindow $t }
function Dump { Get-VeilState $t }
function Until([scriptblock]$Cond, [int]$Ms = 10000) { $sw = [Diagnostics.Stopwatch]::StartNew(); while ($sw.ElapsedMilliseconds -lt $Ms) { if (& $Cond) { return $true }; Start-Sleep -Milliseconds 200 }; return $false }
function Pt($r, $s) { return @([int](($r[0] + $r[2] / 2) * $s), [int](($r[1] + $r[3] / 2) * $s)) }
function Activate { [void][VeilTest.W]::PostMessageW([IntPtr]$t.Hwnd, 0x0006, [IntPtr]1, [IntPtr]::Zero); Start-Sleep -Milliseconds 300 }
function Title { (W).profiles.title }
# The page's report in the window title: R|t=..|o=..|... -> hashtable.
function Report {
    $m = [regex]::Match((Title), 'R\|[^ ]*')
    if (-not $m.Success) { return $null }
    $h = @{}; foreach ($kv in ($m.Value -split '\|' | Select-Object -Skip 1)) { $p = $kv -split '=', 2; $h[$p[0]] = $p[1] }
    return $h
}
function WaitReport { if (Until { (Report) -ne $null } 15000) { return Report } return $null }
function Open([string]$url) {
    Start-Process $Exe -ArgumentList $url | Out-Null
    Start-Sleep -Milliseconds 800
    Until { (W).active_url -eq $url -or (W).active_url -like "$url*" } 8000 | Out-Null
}
function ClickProbe([string]$name) {
    $r = (Dump).probes.$name
    if (-not $r) { throw "no probe '$name'" }
    $p = Pt $r (W).scale; Send-VeilClick $t $p[0] $p[1]; Start-Sleep -Milliseconds 500
}
# Choice i of a drop-down of the panel: open it, then click the choice.
function ChooseOption([string]$name, [int]$i) {
    ClickProbe $name
    if (-not (Until { (W).shields.select -and (Dump).probes."shields-option-$i" } 3000)) { throw "drop-down '$name' did not open" }
    ClickProbe "shields-option-$i"
}
function Panel {
    if (-not (W).shields.panel) {
        $w = W; $r = $w.customize.rects.'tool:site-protection'
        if (-not $r) { throw 'no shield button' }
        $p = Pt $r $w.scale; Send-VeilClick $t $p[0] $p[1]
        Until { (W).shields.panel -and (Dump).probes.'shields-master' } 4000 | Out-Null
    }
}
function ClosePanel { if ((W).shields.panel) { Activate; Send-VeilKey $t 0x1B; Until { -not (W).shields.panel } 3000 | Out-Null } }
# Change one thing in the panel, then the panel's Reload (asked for by the change).
function PanelChange([scriptblock]$Do) {
    Panel
    & $Do
    Until { (Dump).probes.'shields-reload' } 3000 | Out-Null
    $old = Title
    ClickProbe 'shields-reload'
    ClosePanel
    Until { (Report) -eq $null } 5000 | Out-Null
}
function SettingsText { Get-Content -Raw (Join-Path $t.Data 'Default\veil\settings.toml') -ErrorAction SilentlyContinue }

# Local test server (own process, stopped at the end).
$serverCode = {
    $port = [int]$env:VEIL_QA_PORT
    $page = @"
<!doctype html><meta charset=utf-8><title>noscript</title><style>div{height:12px}</style>
<div class="qa-ad-specific">specific</div><div class="qa-generic-ad">generic</div><div id="qa-plain">plain</div><div class="qa-custom">custom</div>
<canvas id=c width=220 height=40></canvas>
<script>window.QA=[]</script>
<script src="http://127.0.0.1:$port/qa-tracker.js?3p"></script>
<script src="/qa-tracker.js?own"></script>
<script>
document.title='loaded';
function h(s){let x=5381;for(let i=0;i<s.length;i++)x=(x*33+s.charCodeAt(i))>>>0;return x.toString(16)}
window.addEventListener('load',()=>setTimeout(()=>{
const hid=q=>getComputedStyle(document.querySelector(q)).display==='none'?1:0;
const cv=document.getElementById('c'),g=cv.getContext('2d');g.font='16px Arial';g.fillStyle='#f60';g.fillRect(10,5,60,20);g.fillStyle='#069';g.fillText('VEIL fingerprint 123',4,24);
const fp=h(cv.toDataURL()),nat=HTMLCanvasElement.prototype.toDataURL.toString().indexOf('[native code]')>0?1:0;
let ls='none';try{ls=localStorage.getItem('qa')||'none';localStorage.setItem('qa','1')}catch(e){ls='err'}
document.title='R|t='+(QA.includes('3p')?1:0)+'|o='+(QA.includes('own')?1:0)+'|s='+hid('.qa-ad-specific')+'|g='+hid('.qa-generic-ad')+'|p='+hid('#qa-plain')+'|x='+hid('.qa-custom')+'|c='+(document.cookie||'none')+'|ls='+ls+'|fp='+fp+'|n='+nat+'|hc='+navigator.hardwareConcurrency;
},2500));
</script>
"@
    $js = "(window.QA=window.QA||[]).push(document.currentScript.src.indexOf('127.0.0.1')>0?'3p':'own')"
    $l = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, $port); $l.Start()
    while ($true) {
        $c = $l.AcceptTcpClient(); $c.ReceiveTimeout = 1500
        try {
            $s = $c.GetStream(); $r = New-Object IO.StreamReader($s)
            $line = $r.ReadLine(); while (($hd = $r.ReadLine()) -ne '' -and $hd -ne $null) { }
            $path = ($line -split ' ')[1]
            $type = 'text/html'; $code = '200 OK'; $extra = ''
            if ($path -like '/qa-tracker.js*') { $body = $js; $type = 'application/javascript' }
            elseif ($path -like '/page*') { $body = $page; $extra = "Set-Cookie: qa=1; Path=/; Max-Age=3600`r`n" }
            elseif ($path -like '/nocookie*') { $body = $page }
            else { $body = 'not found'; $code = '404 Not Found' }
            $resp = "HTTP/1.1 $code`r`nContent-Type: $type`r`nCache-Control: no-store`r`n$extra" + "Content-Length: $($body.Length)`r`nConnection: close`r`n`r`n$body"
            $b = [Text.Encoding]::ASCII.GetBytes($resp); $s.Write($b, 0, $b.Length)
        } catch { } finally { $c.Close() }
    }
}
$env:VEIL_QA_PORT = $Port
$enc = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($serverCode.ToString()))
$server = Start-Process powershell -ArgumentList '-NoProfile', '-EncodedCommand', $enc -WindowStyle Hidden -PassThru
Start-Sleep -Seconds 2
$home1 = "http://localhost:$Port/page"
$other = "http://127.0.0.1:$Port/page"

$t = Start-VeilTest -Exe $Exe -Url $home1 -Settings $settings -Files @{ 'filters\qa.txt' = $list }
try {
    # Filter lists load in the background at startup: load the page once more after that.
    Start-Sleep -Seconds 3
    Open $home1

    # Z1 Standard (default): the third-party tracker is blocked, the site's own copy loads,
    # the site-specific hiding rule applies, the plain element stays, cookies work, the badge
    # counts. (EasyList's `@@://localhost:$generichide` turns generic rules off on localhost:
    # g=0 here is that exception at work; Z10 checks generic hiding on another host.)
    $r = WaitReport
    $w = W
    Check 'Z1 standard blocking + hiding' ($r -and $r.t -eq '0' -and $r.o -eq '1' -and $r.s -eq '1' -and $r.g -eq '0' -and $r.p -eq '0' -and $r.c -eq 'qa=1' -and $w.shields.blocked -ge 1 -and -not $w.shields.down) "report=$(Title) blocked=$($w.shields.blocked)"
    Check 'Z14 custom filter rule' ($r -and $r.x -eq '1') "x=$($r.x)"
    $fpHome = $r.fp
    Save-VeilShot $t (Join-Path $Shots 'z1-standard.png')

    # Z2 fingerprinting: canvas looks native, stable on reload, different on another site.
    Open $home1
    $r2 = WaitReport
    Open $other
    $r3 = WaitReport
    Check 'Z2 fingerprinting per site' ($r2.fp -eq $fpHome -and $r3.fp -and $r3.fp -ne $fpHome -and $r2.n -eq '1') "home=$fpHome again=$($r2.fp) other=$($r3.fp) native=$($r2.n) hc=$($r2.hc)"

    # Z3 the panel: master switch and controls; Aggressive blocks the site's own copy too.
    Open $home1
    WaitReport | Out-Null
    Panel
    Save-VeilShot $t (Join-Path $Shots 'z3-panel-closed.png')
    # The blocked count unfolds the list of blocked hosts.
    ClickProbe 'shields-count'
    $okList = Until { (W).shields.list } 3000
    Start-Sleep -Milliseconds 300
    Save-VeilShot $t (Join-Path $Shots 'z15-list.png')
    ClickProbe 'shields-count'
    Check 'Z15 blocked list unfolds' ($okList -and -not (W).shields.list) "list=$okList"
    # "Advanced controls" opens the per-site controls (remembered in the settings).
    ClickProbe 'shields-controls'
    $okOpen = Until { (SettingsText) -match 'panel_controls = true' } 4000
    Start-Sleep -Milliseconds 400
    Save-VeilShot $t (Join-Path $Shots 'z3-panel.png')
    $okPanel = $okOpen -and (Dump).probes.'shields-master' -and (Dump).probes.'shields-trackers' -and (Dump).probes.'shields-fp'
    ClickProbe 'shields-trackers'
    Until { (W).shields.select -eq 'trackers' } 3000 | Out-Null
    Start-Sleep -Milliseconds 300
    Save-VeilShot $t (Join-Path $Shots 'z3-dropdown.png')
    ClickProbe 'shields-trackers'
    PanelChange { ChooseOption 'shields-trackers' 2 }
    $r = WaitReport
    Check 'Z3 aggressive per site' ($okPanel -and $r -and $r.t -eq '0' -and $r.o -eq '0' -and (SettingsText) -match 'trackers = "aggressive"') "report=$(Title)"

    # Z4 block scripts on the site: the page's own script does not run.
    PanelChange { ClickProbe 'shields-scripts' }
    $okNs = Until { (Title) -match 'noscript' } 8000
    Save-VeilShot $t (Join-Path $Shots 'z4-noscript.png')
    PanelChange { ClickProbe 'shields-scripts' }
    $r = WaitReport
    Check 'Z4 block scripts' ($okNs -and $r) "noscript=$okNs then=$(Title)"

    # Z5 block all cookies on the site.
    PanelChange { ChooseOption 'shields-cookies' 1 }
    $r = WaitReport
    Check 'Z5 block all cookies' ($r -and $r.c -eq 'none') "report=$(Title)"
    PanelChange { ChooseOption 'shields-cookies' 0 }

    # Z6 fingerprinting off on the site: the canvas readout changes (no variation).
    PanelChange { ChooseOption 'shields-fp' 0 }
    $r = WaitReport
    $fpOff = $r.fp
    Check 'Z6 fingerprinting off per site' ($r -and $fpOff -ne $fpHome) "standard=$fpHome off=$fpOff"

    # Z7 Shields down: nothing blocked or hidden, the badge goes, the glyph says down.
    PanelChange { ClickProbe 'shields-master' }
    $r = WaitReport
    $w = W
    Check 'Z7 shields down' ($r -and $r.t -eq '1' -and $r.o -eq '1' -and $r.s -eq '0' -and $r.g -eq '0' -and $w.shields.down -and (SettingsText) -match 'blocking_exceptions = \["localhost"\]') "report=$(Title) down=$($w.shields.down)"
    Save-VeilShot $t (Join-Path $Shots 'z7-down.png')
    # Raised again: the site's own settings come back (Aggressive).
    PanelChange { ClickProbe 'shields-master' }
    $r = WaitReport
    Check 'Z8 shields up again keeps the site settings' ($r -and $r.o -eq '0' -and -not (W).shields.down) "report=$(Title)"
    # Reset to the defaults.
    Panel
    ClickProbe 'shields-reset'
    Check 'Z9 reset site' ((SettingsText) -notmatch "host = .localhost.") "settings has site: $((SettingsText) -match 'host = ')"
    ClosePanel

    # Z10 HTTPS upgrade with fallback: qa.localhost has no HTTPS -> back to http, page loads.
    # (The panel is open: a new tab for another site closes it.)
    Panel
    $wasOpen = (W).shields.panel
    $up = "http://qa.localhost:$Port/page"
    Start-Process $Exe -ArgumentList $up | Out-Null
    $ok = Until { (Report) -ne $null -and (W).active_url -like 'http://qa.localhost*' } 25000
    Check 'Z13 panel follows the tab' ($wasOpen -and -not (W).shields.panel) "was=$wasOpen now=$((W).shields.panel)"
    $log = Get-ChildItem $t.Data -Filter '*.log' -Recurse -ErrorAction SilentlyContinue | Get-Content -ErrorAction SilentlyContinue | Select-String 'https upgrade failed' | Select-Object -First 1
    Check 'Z10 https upgrade falls back' ($ok -and $log) "url=$((W).active_url) log=$([bool]$log)"
    # Z11 generic hiding (##.qa-generic-ad) on a host without a generichide exception.
    $r = Report
    Check 'Z11 generic hiding' ($r -and $r.g -eq '1' -and $r.t -eq '0') "report=$(Title)"

    Save-VeilShot $t (Join-Path $Shots 'z10-fallback.png')

    # A site not in the list keeps its data (Z16 turns "Forget me" on for another one).
    Open "http://localhost:$Port/nocookie"
    $r4 = WaitReport
    Check 'Z17 other sites keep their data' ($r4 -and $r4.c -eq 'qa=1' -and $r4.ls -eq '1') "c=$($r4.c) ls=$($r4.ls)"

    # Z18 the panel's Filter lists button opens Settings > Shields at the filter lists.
    Panel
    ClickProbe 'shields-filters'
    $ok = Until { (W).active_url -match '^(unlisted|veil)://settings/shields$' } 8000
    # Scrolled to the lists: the switch is inside the window.
    $okProbe = Until { $p = (Dump).probes.'filter-list:qa.txt'; $p -and $p[1] -gt 40 -and $p[1] + $p[3] -lt (W).window_size[1] } 6000
    Start-Sleep -Milliseconds 900
    Save-VeilShot $t (Join-Path $Shots 'z18-filter-lists.png')
    Check 'Z18 filter lists page' ($ok -and $okProbe -and -not (W).shields.panel) "url=$((W).active_url) probe=$okProbe"

    # Z19 a list turned off in Settings stops blocking (the QA list blocks /qa-tracker.js).
    ClickProbe 'filter-list:qa.txt'
    $okOff = Until { (SettingsText) -match 'disabled_lists = \["qa.txt"\]' } 4000
    Start-Sleep -Seconds 3
    Open $home1
    $r = WaitReport
    Check 'Z19 filter list off' ($okOff -and $r -and $r.t -eq '1' -and $r.o -eq '1') "off=$okOff report=$(Title)"
    Panel
    ClickProbe 'shields-filters'
    Until { $p = (Dump).probes.'filter-list:qa.txt'; (W).active_url -match '^(unlisted|veil)://settings/shields$' -and $p -and $p[1] -gt 40 -and $p[1] + $p[3] -lt (W).window_size[1] } 6000 | Out-Null
    Start-Sleep -Milliseconds 900
    ClickProbe 'filter-list:qa.txt'
    Until { (SettingsText) -notmatch 'qa.txt' } 4000 | Out-Null
    Start-Sleep -Seconds 3
    Open $home1
    $r = WaitReport
    Check 'Z20 filter list on again' ($r -and $r.t -eq '0') "report=$(Title)"

    # Z12 Settings > Shields shows the Shields defaults.
    Open 'veil://settings/shields'
    $ok = Until { (W).active_url -match '^(unlisted|veil)://settings/shields$' } 8000
    Start-Sleep -Milliseconds 800
    Save-VeilShot $t (Join-Path $Shots 'z12-settings.png')
    Check 'Z12 settings page' $ok "url=$((W).active_url)"

    # Z16 Forget me when I close this site: its cookies and storage go with its last tab.
    # A fresh instance holding only that site's tabs.
    Stop-VeilTest $t
    $fg = "http://forget.localhost:$Port"
    $t = Start-VeilTest -Exe $Exe -Url "$fg/page" -Dir 'veil-forget-qa' -Settings "$settings`npanel_controls = true"
    $r1 = WaitReport
    # Second visit (a second tab): the storage written by the first one is there.
    Open "$fg/nocookie"
    $r2 = WaitReport
    Panel
    ClickProbe 'shields-forget'
    $okSet = Until { (SettingsText) -match 'forget_sites = \["forget.localhost"\]' } 4000
    Save-VeilShot $t (Join-Path $Shots 'z16-forget.png')
    ClosePanel
    # Close both tabs (the last one becomes a new tab page).
    for ($i = 0; $i -lt 4 -and (W).active_url -like "$fg*"; $i++) {
        Send-VeilKey $t 0x57 -Ctrl -Page:((W).focus -eq 'none_or_page'); Start-Sleep -Milliseconds 1000
    }
    $left = "$((W).tabs) $((W).active_url)"
    Start-Sleep -Seconds 2
    Open "$fg/nocookie"
    $r3 = WaitReport
    Check 'Z16 forget me on close' ($okSet -and $r1.c -eq 'qa=1' -and $r2.ls -eq '1' -and $r2.c -eq 'qa=1' -and $r3 -and $r3.c -eq 'none' -and $r3.ls -eq 'none') "set=$okSet first=$($r1.c)/$($r1.ls) again=$($r2.c)/$($r2.ls) after=$($r3.c)/$($r3.ls) left=$left"
}
finally {
    $res | Format-Table -AutoSize -Wrap | Out-String -Width 220 | Write-Host
    Stop-VeilTest $t
    Stop-Process -Id $server.Id -Force -ErrorAction SilentlyContinue
}
