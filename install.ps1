# Installs Volume Boost. Run from the folder holding VolumeBoost.exe and boost_limiter.dll.
# Needs admin once, to put the plugin into Equalizer APO's folder.
param([switch]$Elevated)

$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)

$eq = (Get-ItemProperty 'HKLM:\SOFTWARE\EqualizerAPO' -ErrorAction SilentlyContinue).InstallPath
if (-not $eq) { throw 'Install Equalizer APO first (choco install equalizerapo), then tick your speakers in its Device Selector.' }

if (-not $isAdmin) {
    # Close the running app first so its exe can be replaced.
    Get-Process VolumeBoost -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Process powershell -Verb RunAs -Wait -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$($MyInvocation.MyCommand.Path)`"", '-Elevated'
    $dest = Join-Path $env:LOCALAPPDATA 'Programs\VolumeBoost'
    New-Item -ItemType Directory -Force $dest | Out-Null
    Copy-Item (Join-Path $here 'VolumeBoost.exe') $dest -Force
    Start-Process (Join-Path $dest 'VolumeBoost.exe')
    Write-Host "Installed to $dest"
    return
}

# Elevated part: plugin into VSTPlugins, config folder writable for the app.
$cfg = Join-Path $eq 'config'
$target = Join-Path $eq 'VSTPlugins\boost_limiter.dll'
$boost = Join-Path $cfg 'boost.txt'
Set-Content $boost '# Volume Boost: off' -Encoding ascii
Start-Sleep -Milliseconds 800
try {
    Copy-Item (Join-Path $here 'boost_limiter.dll') $target -Force
} catch {
    # audiodg still holds the old plugin; restarting audio releases it.
    Restart-Service audiosrv -Force
    Copy-Item (Join-Path $here 'boost_limiter.dll') $target -Force
}
$main = Join-Path $cfg 'config.txt'
if (-not (Select-String -Path $main -Pattern '^\s*Include:\s*boost\.txt' -Quiet)) {
    Add-Content $main "`r`nInclude: boost.txt" -Encoding ascii
}
icacls $cfg /grant '*S-1-5-32-545:(OI)(CI)M' | Out-Null
