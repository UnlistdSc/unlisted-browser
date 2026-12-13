. (Join-Path $PSScriptRoot '..\veil-test.ps1')
# Hooks build copy (see scripts/veil-test.ps1); override with $env:UNL_EXE
$script:Exe = if ($env:UNL_EXE) { $env:UNL_EXE } else { Join-Path $env:TEMP 'unl-p1-build\Unlisted.exe' }
$script:Fx = 'file:///' + ((Join-Path $script:VeilRoot 'tests\fixtures') -replace '\\','/')
function Start-P1([string]$Urls, [string]$Extra = '') {
  return Start-VeilTest -Exe $script:Exe -Url $Urls -Dir $(if ($env:UNL_P1_DIR) { $env:UNL_P1_DIR } else { 'unl-p1-profile' }) -Settings "onboarding_version = 2`nsearch_suggestions = false`n$Extra`n$env:UNL_P1_EXTRA`n[appearance]`nauto_hide = 'off'`n"
}
# Fast key: tiny sleeps; the stopwatch starts just before the key-down.
function Send-FastKey([object]$T, [int]$Vk, [switch]$Ctrl, [switch]$Shift, [switch]$Alt, [switch]$Page) {
  $h = if ($Page) { [IntPtr](Get-VeilPageHwnd $T).Render } else { [IntPtr]$T.Hwnd }
  $tid = [VeilTest.W]::GetWindowThreadProcessId($h, [IntPtr]::Zero); $me = [VeilTest.W]::GetCurrentThreadId()
  [void][VeilTest.W]::AttachThreadInput($me, $tid, $true)
  $st = New-Object byte[] 256; [void][VeilTest.W]::GetKeyboardState($st); foreach ($k in 0x10,0xA0,0xA1,0x11,0xA2,0xA3,0x12,0xA4,0xA5) { $st[$k] = 0 }   # modifiers leak through the shared input state of attached threads (Shift+Enter = web search): start and end clean
    $orig = $st.Clone()
  if ($Ctrl) { $st[0x11] = 0x80; $st[0xA2] = 0x80 }; if ($Shift) { $st[0x10] = 0x80; $st[0xA0] = 0x80 }; if ($Alt) { $st[0x12] = 0x80; $st[0xA4] = 0x80 }
  [void][VeilTest.W]::SetKeyboardState($st)
  $scan = [VeilTest.W]::MapVirtualKeyW([uint32]$Vk, 0)
  $down = [IntPtr]([int64]1 -bor ([int64]$scan -shl 16)); $up = [IntPtr]([int64]1 -bor ([int64]$scan -shl 16) -bor (3L -shl 30))
  $md = if ($Alt) { 0x104 } else { 0x100 }; $mu = if ($Alt) { 0x105 } else { 0x101 }
  $script:KeySw = [Diagnostics.Stopwatch]::StartNew()
  [void][VeilTest.W]::PostMessageW($h, $md, [IntPtr]$Vk, $down); Start-Sleep -Milliseconds 5
  [void][VeilTest.W]::PostMessageW($h, $mu, [IntPtr]$Vk, $up); Start-Sleep -Milliseconds 5
  [void][VeilTest.W]::SetKeyboardState($orig); [void][VeilTest.W]::AttachThreadInput($me, $tid, $false)
}
function Read-W([object]$T) { try { $s = [IO.File]::ReadAllText($T.State) | ConvertFrom-Json; return @($s.windows.PSObject.Properties)[0].Value } catch { return $null } }
function Wait-Cond([object]$T, [scriptblock]$Cond, [int]$TimeoutMs = 3000) {
  while ($script:KeySw.ElapsedMilliseconds -lt $TimeoutMs) { $w = Read-W $T; if ($w -and (& $Cond $w)) { return $script:KeySw.ElapsedMilliseconds }; Start-Sleep -Milliseconds 1 }
  return -1
}
function Get-Stats($a) { $v = @($a | ? { $_ -ge 0 } | sort); if (-not $v.Count) { return 'n/a' }; "n=$($v.Count) min=$($v[0]) median=$($v[[int]($v.Count/2)]) p90=$($v[[int]([math]::Min($v.Count-1,[math]::Floor($v.Count*0.9)))]) max=$($v[-1]) ms" }

