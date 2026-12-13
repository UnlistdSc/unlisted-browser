# Separate profiles (D-032) at runtime: the toolbar avatar and its menu, creating a profile from
# Settings -> Profiles (it opens in its own process and folder), cookie isolation between two
# running profiles, renaming, delete refused while the profile is open and done once it is
# closed, an unknown profile id refused at launch. Isolated test root (VEIL_USER_DATA), second
# monitor, posted input to VEIL's own windows only. The only network traffic is to a local test
# server on 127.0.0.1 started by this script (Set-Cookie / document.cookie in the page title).
# Needs the ui-test-hooks build described in scripts/veil-test.ps1:
#   powershell -NoProfile -File scripts/profiles-qa.ps1 [-Exe <Unlisted.exe>]
param([string]$Exe = (Join-Path $env:TEMP 'veil-build2\Unlisted.exe'), [string]$Shots = (Join-Path $env:TEMP 'veil-profiles-qa'), [int]$Port = 47613)
. (Join-Path $PSScriptRoot 'veil-test.ps1')
New-Item -ItemType Directory -Force $Shots | Out-Null
$settings = "onboarding_version = 2`nsearch_suggestions = false`n[appearance]`nauto_hide = 'off'"

$res = New-Object System.Collections.Generic.List[object]
function Check($id, [bool]$ok, $detail) { $res.Add([pscustomobject]@{ Id = $id; Result = $(if ($ok) { 'PASS' } else { 'FAIL' }); Detail = $detail }) }
function W { Get-VeilWindow $t }
function Dump { Get-VeilState $t }
function Until([scriptblock]$Cond, [int]$Ms = 8000) { $sw = [Diagnostics.Stopwatch]::StartNew(); while ($sw.ElapsedMilliseconds -lt $Ms) { if (& $Cond) { return $true }; Start-Sleep -Milliseconds 200 }; return $false }
function Pt($r, $s) { return @([int](($r[0] + $r[2] / 2) * $s), [int](($r[1] + $r[3] / 2) * $s)) }
# A settings-page control (test probes), clicked in the default profile's window.
function ClickProbe([string]$name) {
    $d = Dump; $r = $d.probes.$name
    if (-not $r) { throw "no probe '$name'" }
    $p = Pt $r (W).scale; Send-VeilClick $t $p[0] $p[1]; Start-Sleep -Milliseconds 600
}
function ClickTool([string]$name) {
    $w = W; $r = $w.customize.rects.$name
    if (-not $r) { throw "no tool '$name'" }
    $p = Pt $r $w.scale; Send-VeilClick $t $p[0] $p[1]; Start-Sleep -Milliseconds 600
}
function Palette([string]$q) {
    Send-VeilClick $t 100 700; Start-Sleep -Milliseconds 300
    Send-VeilKey $t 0x4B -Ctrl; Start-Sleep -Milliseconds 500
    Send-VeilText $t $q; Start-Sleep -Milliseconds 400
    Send-VeilKey $t 0x0D; Start-Sleep -Milliseconds 1200
}
# Browser processes (not CEF helpers) of the test root, with their command line.
function Browsers { @(Get-CimInstance Win32_Process -Filter "Name='Unlisted.exe'" | Where-Object { $_.CommandLine -notmatch '--type=' -and $_.ExecutablePath -eq (Resolve-Path $Exe).Path }) }
function ProfileProc([string]$id) { Browsers | Where-Object { $_.CommandLine -match [regex]::Escape("--veil-profile=$id") } | Select-Object -First 1 }
function Titles([int]$procId) { @(Get-VeilWindows $procId | ForEach-Object { $_.Title }) }
function Registry { Get-Content -Raw (Join-Path $t.Data 'profiles.toml') -ErrorAction SilentlyContinue }

# Keyboard input needs the window active (another profile's window may have taken activation).
function Activate { [void][VeilTest.W]::PostMessageW([IntPtr]$t.Hwnd, 0x0006, [IntPtr]1, [IntPtr]::Zero); Start-Sleep -Milliseconds 300 }
# Settings > Profiles through the avatar menu (the last row).
function ManageProfiles {
    ClickTool 'tool:profile'
    $n = @((W).overlays | Where-Object { $_.kind -eq 'menu' })[0].items
    for ($i = 0; $i -lt $n; $i++) { Send-VeilKey $t 0x28; Start-Sleep -Milliseconds 120 }
    Send-VeilKey $t 0x0D; Start-Sleep -Milliseconds 1200
}

# Local test server (its own process, stopped at the end): /set answers with a cookie, every
# page writes document.cookie in its title.
$serverCode = {
    $port = [int]$env:VEIL_QA_PORT
    $l = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, $port); $l.Start()
    while ($true) {
        $c = $l.AcceptTcpClient(); $c.ReceiveTimeout = 2000
        try {
            $s = $c.GetStream(); $r = New-Object IO.StreamReader($s)
            $line = $r.ReadLine(); while (($h = $r.ReadLine()) -ne '' -and $h -ne $null) { }
            $path = ($line -split ' ')[1]
            $body = "<!doctype html><meta charset=utf-8><title>wait</title><body>cookie test<script>document.title='C='+(document.cookie||'none')</script>"
            $extra = if ($path -eq '/set') { "Set-Cookie: veilqa=$port; Path=/; Max-Age=3600`r`n" } else { '' }
            $code = if ($path -like '/favicon*') { '404 Not Found' } else { '200 OK' }
            $resp = "HTTP/1.1 $code`r`nContent-Type: text/html`r`nCache-Control: no-store`r`n$extra" + "Content-Length: $($body.Length)`r`nConnection: close`r`n`r`n$body"
            $b = [Text.Encoding]::ASCII.GetBytes($resp); $s.Write($b, 0, $b.Length)
        } catch { } finally { $c.Close() }
    }
}
$env:VEIL_QA_PORT = $Port
$enc = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($serverCode.ToString()))
$server = Start-Process powershell -ArgumentList '-NoProfile', '-EncodedCommand', $enc -WindowStyle Hidden -PassThru
Start-Sleep -Seconds 2
$base = "http://localhost:$Port"

$t = Start-VeilTest -Exe $Exe -Url "$base/set" -Settings $settings
$second = $null
try {
    Start-Sleep -Seconds 3

    # P1 the default profile: one profile, the avatar on the toolbar, the cookie was set.
    $ok = Until { (W).profiles.title -like 'C=veilqa*' }
    $w = W
    Check 'P1 default profile' ($ok -and $w.profiles.current -eq 'default' -and @($w.profiles.list).Count -eq 1 -and $w.customize.rects.'tool:profile' -and $w.profiles.title -notmatch '\(') "current=$($w.profiles.current) n=$(@($w.profiles.list).Count) title=$($w.profiles.title)"
    Save-VeilShot $t (Join-Path $Shots 'p1-avatar.png')

    # P2 the avatar opens the profile menu: this profile and "Add or manage profiles...".
    ClickTool 'tool:profile'
    $w = W; $menu = @($w.overlays | Where-Object { $_.kind -eq 'menu' })
    Check 'P2 profile menu' ($menu.Count -eq 1 -and $menu[0].items -eq 2) "menus=$($menu.Count) items=$($menu[0].items)"
    Save-VeilShot $t (Join-Path $Shots 'p2-menu.png')
    # Down twice + Enter = "Add or manage profiles..." -> Settings > Profiles.
    Send-VeilKey $t 0x28; Start-Sleep -Milliseconds 150; Send-VeilKey $t 0x28; Start-Sleep -Milliseconds 150; Send-VeilKey $t 0x0D
    Start-Sleep -Milliseconds 800
    $ok = Until { (W).active_url -match '^(unlisted|veil)://settings/profiles$' -and (Dump).probes.'profile-name' }
    Check 'P3 manage opens Settings > Profiles' $ok "url=$((W).active_url)"
    Save-VeilShot $t (Join-Path $Shots 'p3-page.png')

    # P4 create "Work": listed in profiles.toml, opened in its own process and folder.
    ClickProbe 'profile-name'
    Send-VeilText $t 'Work'; Start-Sleep -Milliseconds 300
    Send-VeilKey $t 0x0D
    $ok = Until { ProfileProc 'profile-1' } 15000
    $second = ProfileProc 'profile-1'
    $ok2 = $second -and (Until { (Titles $second.ProcessId) -match '(Unlisted|VEIL) \(Work\)' } 20000)
    $root = Join-Path $t.Data 'Profiles\profile-1'
    $okDirs = Until { (Test-Path (Join-Path $root 'Default\veil\veil.db')) -and (Test-Path (Join-Path $root 'veil-instance.lock')) }
    Check 'P4 create opens the profile' ($ok -and $ok2 -and $okDirs -and (Registry) -match 'id = "profile-1"' -and (Registry) -match 'name = "Work"') "proc=$($second.ProcessId) titles=$((Titles $second.ProcessId) -join ' | ') dirs=$okDirs"

    # P5 cookies are separate: the same page sees the cookie in Personal, none in Work.
    Start-Process $Exe -ArgumentList '--veil-profile=profile-1', "$base/show" | Out-Null
    $okWork = Until { (Titles $second.ProcessId) -match '^C=none - (Unlisted|VEIL) \(Work\)$' } 15000
    Start-Process $Exe -ArgumentList "$base/show" | Out-Null
    $okHome = Until { (Titles $t.Pid) -match '^C=veilqa=\d+ - (Unlisted|VEIL) \(Main\)$' } 15000
    Check 'P5 cookies are separate' ($okWork -and $okHome) "work=$((Titles $second.ProcessId) -join ' | ') personal=$((Titles $t.Pid) -join ' | ')"
    $st2 = Get-Content -Raw (Join-Path $t.Data 'ui-state-profile-1.json') -ErrorAction SilentlyContinue | ConvertFrom-Json
    $w2 = @($st2.windows.PSObject.Properties)[0].Value
    Check 'P6 the other process is the Work profile' ($w2.profiles.current -eq 'profile-1' -and @($w2.profiles.list).Count -eq 2) "current=$($w2.profiles.current) n=$(@($w2.profiles.list).Count)"

    # P7 an open profile cannot be deleted (the button is disabled; nothing is removed).
    Activate
    ManageProfiles
    $okPage = Until { (W).active_url -match '^(unlisted|veil)://settings/profiles$' -and (Dump).probes.'profile-delete:profile-1' }
    ClickProbe 'profile-delete:profile-1'
    Check 'P7 delete refused while open' ($okPage -and (Test-Path (Join-Path $root 'Default\veil\veil.db')) -and (Registry) -match 'profile-1' -and -not (Dump).probes.'profile-delete-run:profile-1') "page=$okPage folder=$(Test-Path $root)"
    Save-VeilShot $t (Join-Path $Shots 'p7-open.png')

    # P8 rename while it is open: the list and the other window's title follow.
    Activate
    ClickProbe 'profile-edit:profile-1'
    Send-VeilKey $t 0x41 -Ctrl; Start-Sleep -Milliseconds 150
    Send-VeilText $t 'Office'; Start-Sleep -Milliseconds 200
    Send-VeilKey $t 0x0D
    $ok = Until { (Registry) -match 'name = "Office"' }
    Check 'P8 rename' $ok "registry=$((Registry) -replace "`r?`n", ' ')"
    Save-VeilShot $t (Join-Path $Shots 'p8-renamed.png')

    # P9 close the Work profile, then delete it: confirm, folder and entry gone.
    $wh = (Get-VeilWindows $second.ProcessId | Where-Object { $_.Title -match 'Unlisted|VEIL' } | Select-Object -First 1).Hwnd
    [void][VeilTest.W]::PostMessageW([IntPtr]$wh, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
    try { Wait-Process -Id $second.ProcessId -Timeout 20 -ErrorAction Stop } catch { }
    Start-Sleep -Seconds 3   # the page re-reads which profiles are open
    ClickProbe 'profile-delete:profile-1'
    $okConfirm = Until { (Dump).probes.'profile-delete-run:profile-1' } 3000
    Save-VeilShot $t (Join-Path $Shots 'p9-confirm.png')
    ClickProbe 'profile-delete-run:profile-1'
    $ok = Until { -not (Test-Path $root) -and (Registry) -notmatch 'profile-1' }
    $left = @(Get-ChildItem (Join-Path $t.Data 'Profiles') -Force -ErrorAction SilentlyContinue).Count
    Check 'P9 delete after close' ($okConfirm -and $ok -and $left -eq 0) "confirm=$okConfirm gone=$ok left=$left"
    Save-VeilShot $t (Join-Path $Shots 'p9-deleted.png')

    # P10 an unknown profile id is refused at launch (message box, exit code 6, no folder).
    $bad = Start-Process $Exe -ArgumentList '--veil-profile=profile-9' -PassThru
    $box = $null
    $null = $bad.Handle   # keep a handle so the exit code stays readable
    for ($i = 0; $i -lt 60 -and -not $box; $i++) { Start-Sleep -Milliseconds 250; $box = Get-VeilWindows $bad.Id | Where-Object { $_.Title -eq 'Unlisted' } | Select-Object -First 1 }
    $boxText = $box.Title
    if ($box) { [void][VeilTest.W]::PostMessageW([IntPtr]$box.Hwnd, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) }
    try { Wait-Process -Id $bad.Id -Timeout 10 -ErrorAction Stop } catch { }
    $bad.Refresh()
    Check 'P10 unknown profile refused' ($bad.HasExited -and $bad.ExitCode -eq 6 -and -not (Test-Path (Join-Path $t.Data 'Profiles\profile-9'))) "exited=$($bad.HasExited) code=$($bad.ExitCode) box=$boxText"
}
finally {
    $res | Format-Table -AutoSize -Wrap | Out-String -Width 220 | Write-Host
    if ($second -and (Get-Process -Id $second.ProcessId -ErrorAction SilentlyContinue)) { Stop-Process -Id $second.ProcessId -ErrorAction SilentlyContinue }
    Stop-VeilTest $t
    Stop-Process -Id $server.Id -Force -ErrorAction SilentlyContinue
}
