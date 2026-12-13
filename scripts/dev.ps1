# VEIL developer environment.
# Loads the MSVC toolchain, VS-bundled CMake + Ninja (needed by cef-dll-sys) and a
# shared CEF_PATH so the ~400 MB CEF distribution is downloaded once per version.
#
# Usage:  scripts/dev.ps1 cargo build -p veil-desktop --lib
#         scripts/dev.ps1            (just prints the resolved environment)
# NOTE: no param() block on purpose. An advanced script gets PowerShell common
# parameters, and `-p` would bind to -PipelineVariable instead of reaching cargo.
$Command = $args
$ErrorActionPreference = 'Stop'

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $vs) { throw 'MSVC build tools not found (install VS 2022 Build Tools with C++ workload).' }

if (-not $env:VEIL_DEV_ENV) {
    $vcvars = Join-Path $vs 'VC\Auxiliary\Build\vcvars64.bat'
    # vcvars prints benign warnings on stderr; PowerShell 5.1 would treat them as errors.
    cmd /c "`"$vcvars`" >nul 2>&1 && set" | ForEach-Object {
        if ($_ -match '^([^=]+)=(.*)$') { Set-Item -Path "env:$($Matches[1])" -Value $Matches[2] }
    }
    $cm = Join-Path $vs 'Common7\IDE\CommonExtensions\Microsoft\CMake'
    $env:PATH = "$cm\CMake\bin;$cm\Ninja;$env:PATH"
    $env:VEIL_DEV_ENV = '1'
}

# CEF binary distribution location (outside the repo; versioned subdirectory created by cef-dll-sys).
if (-not $env:CEF_PATH) { $env:CEF_PATH = Join-Path $env:LOCALAPPDATA 'veil-dev\cef' }

if ($Command) {
    $ErrorActionPreference = 'Continue'  # cargo reports progress on stderr
    $exe, $rest = $Command
    & $exe @rest
    exit $LASTEXITCODE
} else {
    "MSVC:  $vs"; "cmake: $((Get-Command cmake).Source)"; "ninja: $((Get-Command ninja).Source)"; "CEF_PATH: $env:CEF_PATH"
}
