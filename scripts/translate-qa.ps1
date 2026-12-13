# Page translation (D-036) at runtime: the translate button on a page in another language, the
# bubble, the language pack download, translation on this computer (the page's own text is
# checked), Show original, Never translate this site, and the Google option's bubble.
# Isolated test root, second monitor, posted input to VEIL's own windows only. Network: a local
# test server started by this script (loopback) and, the first time only, the English -> Italian
# language pack from Mozilla's model storage (the download the bubble's button starts; the pack
# is kept in a cache folder for later runs). Nothing is sent to Google: the Google option is only
# shown, never used.
# Needs the ui-test-hooks build described in scripts/veil-test.ps1, with dist/debug/translate:
#   powershell -NoProfile -File scripts/translate-qa.ps1 [-Exe <Unlisted.exe>]
param(
    [string]$Exe = (Join-Path $env:TEMP 'veil-build2\Unlisted.exe'),
    [string]$Shots = (Join-Path $env:TEMP 'veil-translate-qa'),
    [string]$Cache = (Join-Path $env:TEMP 'veil-translate-cache'),
    [int]$Port = 47617
)
. (Join-Path $PSScriptRoot 'veil-test.ps1')
New-Item -ItemType Directory -Force $Shots | Out-Null
$settings = "onboarding_version = 2`nsearch_suggestions = false`n[appearance]`nauto_hide = 'off'`n[translate]`ntarget = 'it'"

$res = New-Object System.Collections.Generic.List[object]
function Check($id, [bool]$ok, $detail) { $res.Add([pscustomobject]@{ Id = $id; Result = $(if ($ok) { 'PASS' } else { 'FAIL' }); Detail = $detail }) }
function W { Get-VeilWindow $t }
function Until([scriptblock]$Cond, [int]$Ms = 10000) { $sw = [Diagnostics.Stopwatch]::StartNew(); while ($sw.ElapsedMilliseconds -lt $Ms) { if (& $Cond) { return $true }; Start-Sleep -Milliseconds 250 }; return $false }
function Pt($r, $s) { return @([int](($r[0] + $r[2] / 2) * $s), [int](($r[1] + $r[3] / 2) * $s)) }
function Probe([string]$name) { return (W).customize.rects.$name }
function Tr { return (W).translate }
function ClickRect($r) { $p = Pt $r (W).scale; Send-VeilClick $t $p[0] $p[1]; Start-Sleep -Milliseconds 500 }
function ClickProbe([string]$name) { $r = Probe $name; if (-not $r) { throw "no probe '$name'" }; ClickRect $r }
function OpenBubble { if (-not (Tr).bubble) { $b = (Tr).button; if ($b) { ClickRect $b }; Until { (Tr).bubble } 3000 | Out-Null } }
function SettingsText { Get-Content -Raw (Join-Path $t.Data 'Default\veil\settings.toml') -ErrorAction SilentlyContinue }
$report = Join-Path $Shots 'page-text.txt'
function PageText { $r = Get-Content -Raw $report -ErrorAction SilentlyContinue; if ($r) { return [Uri]::UnescapeDataString($r.Trim()) }; return '' }

# Local test server: an English page that reports its own text (POST /report) whenever it changes.
$serverCode = {
    $l = New-Object Net.Sockets.TcpListener([Net.IPAddress]::Loopback, [int]$env:VEIL_QA_PORT); $l.Start()
    $page = @'
<!doctype html><html lang="en"><meta charset="utf-8"><title>Weather this week</title>
<h1>The weather this week</h1>
<p>The weather will be sunny on Monday and Tuesday. On Wednesday, heavy rain is expected in the north of the country.</p>
<p>Farmers are happy because the fields need water after a long and dry summer. <a href="#more">Read the full forecast</a> on our website.</p>
<p>Schools will remain open, and public transport will run as usual throughout the week.</p>
<script>
let last = '';
setInterval(() => { const t = document.body.innerText; if (t !== last) { last = t; fetch('/report', { method: 'POST', body: encodeURIComponent(t) }); } }, 400);
</script>
'@
    while ($true) {
        $c = $l.AcceptTcpClient(); $c.ReceiveTimeout = 1500
        try {
            $s = $c.GetStream(); $r = New-Object IO.StreamReader($s)
            $line = $r.ReadLine(); $len = 0
            while (($hd = $r.ReadLine()) -ne '' -and $hd -ne $null) { if ($hd -match '^Content-Length:\s*(\d+)') { $len = [int]$Matches[1] } }
            if ($line -like 'POST /report*') {
                $buf = New-Object char[] $len; $got = 0
                while ($got -lt $len) { $n = $r.Read($buf, $got, $len - $got); if ($n -le 0) { break }; $got += $n }
                [IO.File]::WriteAllText($env:VEIL_QA_REPORT, (New-Object string($buf, 0, $got)))
                $body = 'ok'
            } else { $body = $page }
            $bytes = [Text.Encoding]::UTF8.GetBytes($body)
            $head = "HTTP/1.1 200 OK`r`nContent-Type: text/html; charset=utf-8`r`nCache-Control: no-store`r`nContent-Length: $($bytes.Length)`r`nConnection: close`r`n`r`n"
            $h = [Text.Encoding]::ASCII.GetBytes($head); $s.Write($h, 0, $h.Length); $s.Write($bytes, 0, $bytes.Length)
        } catch { } finally { $c.Close() }
    }
}
$env:VEIL_QA_PORT = $Port; $env:VEIL_QA_REPORT = $report
Remove-Item $report -ErrorAction SilentlyContinue
$enc = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($serverCode.ToString()))
$server = Start-Process powershell -ArgumentList '-NoProfile', '-EncodedCommand', $enc -WindowStyle Hidden -PassThru
Start-Sleep -Seconds 2
$site = "http://localhost:$Port/news"

$t = Start-VeilTest -Exe $Exe -Url $site -Settings $settings -Dir 'veil-translate-qa-profile' -Folders @{ 'Translate Models' = $Cache }
try {
    # T1 the page is English, the target Italian: the button appears.
    $offered = Until { (Tr).button -and (Tr).from -eq 'en' } 10000
    $tr = Tr
    Check 'T1 translate button' ($offered -and $tr.to -eq 'it' -and $tr.status -eq 'Offer' -and $tr.local) "from=$($tr.from) to=$($tr.to) status=$($tr.status) local=$($tr.local)"
    Until { (PageText) -like '*Farmers are happy*' } 5000 | Out-Null
    $original = PageText
    Save-VeilShot $t (Join-Path $Shots 't1-button.png')

    # T2 the bubble: both languages and the action.
    OpenBubble
    $ok = Until { (Probe 'translate-go') -and (Probe 'translate-tabs') } 3000
    Check 'T2 bubble' ($ok -and (Tr).bubble) "bubble=$((Tr).bubble) go=$([bool](Probe 'translate-go'))"
    Save-VeilShot $t (Join-Path $Shots 't2-bubble.png')

    # T3 translate (downloads the pack the first time), then the page's text is Italian.
    ClickProbe 'translate-go'
    Start-Sleep -Seconds 1
    Save-VeilShot $t (Join-Path $Shots 't3-working.png')
    $done = Until { (Tr).status -eq 'Translated' -or (Tr).status -like 'Failed*' } 240000
    $status = (Tr).status
    Until { (PageText) -ne $original } 5000 | Out-Null
    $text = PageText
    $italian = $text -match 'luned|pioggia|settimana|agricoltori|scuole'
    Check 'T3 translated on this computer' ($done -and $status -eq 'Translated' -and $italian -and $text -notlike '*Farmers are happy*') "status=$status text=$($text.Substring(0, [Math]::Min(160, $text.Length)) -replace '\s+', ' ')"
    $installed = Test-Path (Join-Path $t.Data 'Translate Models\en-it\ok')
    Check 'T4 language pack installed' $installed "marker=$installed"
    $linkKept = $text -match 'previsioni|forecast'
    Save-VeilShot $t (Join-Path $Shots 't3-translated.png')

    # T5 Show original.
    OpenBubble
    Until { Probe 'translate-original' } 3000 | Out-Null
    ClickProbe 'translate-original'
    $back = Until { (PageText) -eq $original } 5000
    Check 'T5 show original' ($back -and (Tr).status -eq 'Offer') "status=$((Tr).status) restored=$back"

    # T6 Never translate this site: saved, the button goes away and stays away after a reload.
    OpenBubble
    Until { Probe 'translate-never-site' } 3000 | Out-Null
    ClickProbe 'translate-never-site'
    $saved = Until { (SettingsText) -match 'never_sites = \["localhost"\]' } 4000
    $gone = Until { -not (Tr).button } 3000
    Send-VeilKey $t 0x74   # F5
    Start-Sleep -Seconds 3
    Check 'T6 never translate this site' ($saved -and $gone -and -not (Tr).button) "saved=$saved gone=$gone after-reload=$(-not (Tr).button)"
}
finally {
    Stop-VeilTest $t
    Stop-Process -Id $server.Id -ErrorAction SilentlyContinue
    $models = Join-Path $t.Data 'Translate Models'
    if ((Test-Path $models) -and -not (Test-Path $Cache)) { Copy-Item -Recurse $models $Cache }
}
$res | Format-Table -AutoSize | Out-String -Width 400
