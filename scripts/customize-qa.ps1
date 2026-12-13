# Customize Interface (D-031) at runtime: opening the editor, moving tools with the panel and by
# drag and drop (panel rows and the real toolbar), Undo / Redo, sidebar and page options, a
# preset, Cancel, Save, Escape, the sidebar edge, and persistence across a restart. Local
# fixtures only (no network). Isolated test instance (own profile, second monitor, posted input
# to VEIL's own windows only). Element positions come from the test hooks (`customize.rects`).
# Needs the ui-test-hooks build described in scripts/veil-test.ps1:
#   powershell -NoProfile -File scripts/customize-qa.ps1 [-Exe <Unlisted.exe>]
param([string]$Exe = (Join-Path $env:TEMP 'veil-build2\Unlisted.exe'), [string]$Shots = (Join-Path $env:TEMP 'veil-customize-qa'))
. (Join-Path $PSScriptRoot 'veil-test.ps1')
New-Item -ItemType Directory -Force $Shots | Out-Null
$fx = 'file:///' + ((Join-Path $script:VeilRoot 'tests\fixtures') -replace '\\', '/')
$settings = "onboarding_version = 2`nsearch_suggestions = false`n[appearance]`nauto_hide = 'off'"
Add-Type -Namespace CustomizeQa -Name W -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetWindowPos(System.IntPtr h, System.IntPtr a, int x, int y, int cx, int cy, uint f);
'@ -ErrorAction SilentlyContinue

$res = New-Object System.Collections.Generic.List[object]
function Check($id, [bool]$ok, $detail) { $res.Add([pscustomobject]@{ Id = $id; Result = $(if ($ok) { 'PASS' } else { 'FAIL' }); Detail = $detail }) }
function W { Get-VeilWindow $t }
function Cz { (W).customize }
function WaitC([scriptblock]$Cond, [int]$Ms = 3000) { $sw = [Diagnostics.Stopwatch]::StartNew(); while ($sw.ElapsedMilliseconds -lt $Ms) { $c = Cz; if ($c -and (& $Cond $c)) { return $true }; Start-Sleep -Milliseconds 100 }; return $false }
# Centre of a named element, in window pixels.
function At([string]$name) {
    $w = W; $r = $w.customize.rects.$name
    if (-not $r) { throw "no element '$name' on screen" }
    $s = $w.scale
    return @([int](($r[0] + $r[2] / 2) * $s), [int](($r[1] + $r[3] / 2) * $s))
}
function Click([string]$name) { $p = At $name; Send-VeilClick $t $p[0] $p[1]; Start-Sleep -Milliseconds 500 }
function Drag([string]$from, [string]$to) {
    $a = At $from; $b = At $to
    Send-VeilDrag $t $a[0] $a[1] $b[0] $b[1] -Steps 16 -StepMs 30; Start-Sleep -Milliseconds 600
}
function Palette([string]$q) {
    Send-VeilClick $t 100 700; Start-Sleep -Milliseconds 300   # GPUI focus (empty sidebar)
    Send-VeilKey $t 0x4B -Ctrl; Start-Sleep -Milliseconds 500
    Send-VeilText $t $q; Start-Sleep -Milliseconds 400
    Send-VeilKey $t 0x0D; Start-Sleep -Milliseconds 900
}
function Arr($c) { "start=$($c.start -join ',') end=$($c.end -join ',') sidebar=$($c.sidebar -join ',')" }

$t = Start-VeilTest -Exe $Exe -Url "$fx/article.html" -Settings $settings
[CustomizeQa.W]::SetWindowPos([IntPtr]$t.Hwnd, [IntPtr]::Zero, -1920, 0, 1366, 800, 0x0014) | Out-Null
try {
    Start-Sleep -Seconds 3

    # C1 the command bar opens the editor: panel shown, focused, occluding the page; the
    # arrangement is the default (Standard preset).

    Palette 'customize interface'
    $ok = WaitC { param($c) $c.open -and $c.rects.panel }
    $w = W; $c = $w.customize; $first = "$(Arr $c) $($c.layout) $($c.width) $($c.compact) $($c.right)"
    Check 'C1 editor opens' ($ok -and $c.focused -and ($w.occluders -contains 'Customize') -and $c.rects.'zone:start' -and $c.rects.'bar:back') "open=$($c.open) focused=$($c.focused) preset=$($c.preset) occluders=$($w.occluders -join ',') $(Arr $c)"
    Save-VeilShot $t (Join-Path $Shots 'c1-editor.png')

    # C2 click a hidden tool, then "Toolbar, left": it is added there (and shown on the toolbar).
    Click 'chip:home'
    Click 'opt:to-start'
    $c = Cz
    Check 'C2 place with the panel' ($c.selected -eq 'home' -and ($c.start -join ',') -eq 'back,forward,reload,home' -and $c.rects.'bar:home' -and $c.undo -eq 1) "selected=$($c.selected) undo=$($c.undo) $(Arr $c)"

    # C3 drag on the real toolbar: Home onto Back takes Back's place.
    Drag 'bar:home' 'bar:back'
    $c = Cz
    Check 'C3 drag on the toolbar' (($c.start -join ',') -eq 'home,back,forward,reload' -and $c.undo -eq 2) "undo=$($c.undo) $(Arr $c)"

    # C4 drag a panel chip onto the "Not shown" row: hidden.
    Drag 'chip:site-protection' 'row:hidden'
    $c = Cz
    Check 'C4 drag to hide' (($c.end -join ',') -eq 'reader,profile' -and ($c.hidden -contains 'site-protection')) "$(Arr $c)"
    Save-VeilShot $t (Join-Path $Shots 'c4-arranged.png')

    # C5 Ctrl+Z puts the shield back, Ctrl+Y hides it again, Ctrl+Z once more.
    Send-VeilKey $t 0x5A -Ctrl; Start-Sleep -Milliseconds 400
    $u = Cz
    Send-VeilKey $t 0x59 -Ctrl; Start-Sleep -Milliseconds 400
    $r = Cz
    Send-VeilKey $t 0x5A -Ctrl; Start-Sleep -Milliseconds 400
    $c = Cz
    Check 'C5 undo and redo' (($u.end -join ',') -eq 'reader,site-protection,profile' -and ($r.end -join ',') -eq 'reader,profile' -and ($c.end -join ',') -eq 'reader,site-protection,profile' -and $c.redo -eq 1) "undo->$($u.end -join ',') redo->$($r.end -join ',') again->$($c.end -join ',') redo=$($c.redo)"

    # C6 sidebar page: right side, wider; then back to the left.
    Click 'tab:sidebar'
    Click 'opt:side-right'
    Click 'opt:wider'
    $c = Cz
    $okR = $c.right -and $c.width -eq 216
    Save-VeilShot $t (Join-Path $Shots 'c6-right.png')
    Click 'opt:side-left'
    $c = Cz
    Check 'C6 sidebar options' ($okR -and -not $c.right -and $c.section -eq 'sidebar') "right then left=$($c.right) width=$($c.width)"

    # C7 the sidebar edge sets the saved width while the editor is open.
    $w = W; $s = $w.scale
    $edge = [int]((($w.viewport[0]) / $s - 3) * $s)
    $before = (Cz).width
    Send-VeilDrag $t $edge 400 ($edge + [int](40 * $s)) 400 -Steps 10 -StepMs 30; Start-Sleep -Milliseconds 700
    $c = Cz
    Check 'C7 sidebar edge' ($c.width -ge $before + 30 -and $c.width -le $before + 50) "width $before -> $($c.width) (edge x=$edge)"

    # C8 presets: Minimal puts the toolbar in the sidebar, the page edge to edge.
    Click 'tab:presets'
    Click 'preset:Minimal'
    $c = Cz
    $okM = $c.layout -eq 'Single' -and $c.compact -and $c.preset -eq 'Minimal' -and $c.rects.'bar:back'
    Save-VeilShot $t (Join-Path $Shots 'c8-minimal.png')
    Check 'C8 preset' $okM "layout=$($c.layout) compact=$($c.compact) preset=$($c.preset) $(Arr $c)"

    # C9 Cancel restores the arrangement the editor opened with.
    Click 'cz-cancel'
    $w = W; $c = $w.customize
    Check 'C9 cancel' (-not $c.open -and "$(Arr $c) $($c.layout) $($c.width) $($c.compact) $($c.right)" -eq $first -and -not ($w.occluders -contains 'Customize')) "open=$($c.open) preset=$($c.preset) width=$($c.width) $(Arr $c)"

    # C10 open again, add Home after the shield, Save.
    Palette 'customize interface'
    Click 'chip:home'
    Click 'opt:to-end'
    Click 'cz-save'
    $c = Cz
    Check 'C10 save' (-not $c.open -and ($c.end -join ',') -eq 'reader,site-protection,profile,home' -and $c.rects.'tool:home') "open=$($c.open) $(Arr $c) toolbar home=$([bool]$c.rects.'tool:home')"

    # C11 the saved Home button works (opens the new tab page).
    Click 'tool:home'
    $w = W
    Check 'C11 tool runs' ($w.page -eq 'new_tab') "page=$($w.page)"

    # C12 Escape closes the editor and keeps the changes.
    Palette 'customize interface'
    Click 'chip:history'
    Click 'opt:hide'
    Send-VeilKey $t 0x1B; Start-Sleep -Milliseconds 500
    $c = Cz
    Check 'C12 escape keeps' (-not $c.open -and ($c.hidden -contains 'history') -and -not $c.rects.'tool:history') "open=$($c.open) $(Arr $c)"
    Save-VeilShot $t (Join-Path $Shots 'c12-saved.png')
} finally {
    Stop-VeilTest $t
}

# C13 persistence: the next launch shows the saved arrangement.
$file = Join-Path $t.Data 'Default\veil\settings.toml'
$text = Get-Content -Raw $file
$okFile = $text -match 'toolbar_end = \[\s*"reader",\s*"site-protection",\s*"profile",\s*"home",?\s*\]' -and $text -notmatch '"history"'
$env:VEIL_USER_DATA = $t.Data
$proc = Start-Process $Exe -PassThru
try {
    $hwnd = 0
    for ($i = 0; $i -lt 60 -and $hwnd -eq 0; $i++) { Start-Sleep -Milliseconds 500; $x = Get-VeilWindows $proc.Id | Where-Object { $_.Title } | Select-Object -First 1; if ($x) { $hwnd = $x.Hwnd } }
    $t = [pscustomobject]@{ Pid = $proc.Id; Hwnd = $hwnd; State = $t.State; Data = $t.Data }
    Start-Sleep -Seconds 4
    $c = Cz
    Check 'C13 persists' ($okFile -and ($c.end -join ',') -eq 'reader,site-protection,profile,home' -and $c.rects.'tool:home') "file=$okFile $(Arr $c)"
} finally {
    Stop-VeilTest $t
}

$res | Format-Table -AutoSize -Wrap | Out-String -Width 220
