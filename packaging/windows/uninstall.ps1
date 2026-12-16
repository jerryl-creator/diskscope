# DiskSight uninstaller. Your settings in %APPDATA%\disksight are kept.
$ErrorActionPreference = 'Stop'
$dest = Join-Path $env:LOCALAPPDATA 'Programs\disksight'

if (Get-Process -Name 'disksight-gui', 'disksight' -ErrorAction SilentlyContinue) {
    Write-Host 'Please close DiskSight first, then uninstall again.' -ForegroundColor Yellow
    Read-Host 'Press Enter to exit' | Out-Null
    exit 1
}

$menu = [Environment]::GetFolderPath('Programs')
foreach ($n in 'DiskSight.lnk', 'DiskSight (terminal).lnk') {
    Remove-Item -Force -ErrorAction SilentlyContinue -Path (Join-Path $menu $n)
}
Remove-Item -Force -Recurse -ErrorAction SilentlyContinue -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\disksight'

# This script runs from inside the install folder: remove it a moment
# after exiting.
Start-Process -WindowStyle Hidden -FilePath 'cmd.exe' -ArgumentList '/c', "timeout /t 2 /nobreak >nul & rmdir /s /q `"$dest`""
Write-Host 'DiskSight was removed.' -ForegroundColor Green
