# Builds and installs the Equalizer APO guard as an elevated logon task.
# Usage: powershell -ExecutionPolicy Bypass -File install-guard.ps1
param([string]$Exe = '', [string]$User = '')

$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole('Administrators')

if (-not $admin) {
    $csc = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
    $out = Join-Path $env:TEMP 'ApoGuard.exe'
    & $csc /nologo /optimize /target:winexe /platform:x64 "/out:$out" /r:System.ServiceProcess.dll (Join-Path $here 'ApoGuard.cs')
    if ($LASTEXITCODE -ne 0) { throw 'Build failed' }
    $me = "$env:USERDOMAIN\$env:USERNAME"
    Start-Process powershell -Verb RunAs -Wait -ArgumentList @(
        '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$($MyInvocation.MyCommand.Path)`"",
        '-Exe', "`"$out`"", '-User', "`"$me`"")
    exit
}

$dir = 'C:\Program Files\VolumeBoost'
New-Item -ItemType Directory -Force $dir | Out-Null
Stop-ScheduledTask -TaskName 'Volume Boost APO Guard' -ErrorAction SilentlyContinue
Get-Process ApoGuard -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 500
Copy-Item $Exe (Join-Path $dir 'ApoGuard.exe') -Force

$action = New-ScheduledTaskAction -Execute (Join-Path $dir 'ApoGuard.exe')
$trigger = New-ScheduledTaskTrigger -AtLogOn -User $User
$principal = New-ScheduledTaskPrincipal -UserId $User -LogonType Interactive -RunLevel Highest
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
    -ExecutionTimeLimit ([TimeSpan]::Zero) -RestartCount 3 -RestartInterval (New-TimeSpan -Minutes 1)
Register-ScheduledTask -TaskName 'Volume Boost APO Guard' -Action $action -Trigger $trigger `
    -Principal $principal -Settings $settings -Force | Out-Null
Start-ScheduledTask -TaskName 'Volume Boost APO Guard'
