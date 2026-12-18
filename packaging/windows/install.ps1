# DiskSight Classic installer: per-user, no administrator rights needed.
# Copies the egui app and the terminal app to %LOCALAPPDATA%\Programs\disksight,
# adds Start menu shortcuts and an entry in Settings > Apps > Installed apps.
# The new DiskSight app has its own installer (DiskSight.lnk, its own
# Installed apps entry), so the names here must stay apart from it.
$ErrorActionPreference = 'Stop'
$Version = '__VERSION__'
$src  = Split-Path -Parent $MyInvocation.MyCommand.Path
$dest = Join-Path $env:LOCALAPPDATA 'Programs\disksight'

if (Get-Process -Name 'disksight-gui', 'disksight' -ErrorAction SilentlyContinue) {
    Write-Host 'Please close DiskSight Classic first, then run the installer again.' -ForegroundColor Yellow
    exit 1
}

$menu = [Environment]::GetFolderPath('Programs')
$uninst = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'

# Up to 0.9 this install used the names the new app now has: take back
# the old shortcut and Installed apps entry, but only if they are ours.
$oldLnk = Join-Path $menu 'DiskSight.lnk'
if (Test-Path $oldLnk) {
    $shell0 = New-Object -ComObject WScript.Shell
    if ($shell0.CreateShortcut($oldLnk).TargetPath -like "$dest\*") { Remove-Item -Force $oldLnk }
}
$oldKey = Join-Path $uninst 'disksight'
if ((Test-Path $oldKey) -and ((Get-ItemProperty $oldKey).InstallLocation -eq $dest)) {
    Remove-Item -Force -Recurse $oldKey
}

# Before 0.8 the app was called diskscope: remove that install (settings
# and history move over on first start).
if (Get-Process -Name 'diskscope-gui', 'diskscope' -ErrorAction SilentlyContinue) {
    Write-Host 'Please close diskscope (the old version) first, then run the installer again.' -ForegroundColor Yellow
    exit 1
}
$old = Join-Path $env:LOCALAPPDATA 'Programs\diskscope'
Remove-Item -Force -Recurse -ErrorAction SilentlyContinue -Path $old
foreach ($n in 'diskscope.lnk', 'diskscope (terminal).lnk') {
    Remove-Item -Force -ErrorAction SilentlyContinue -Path (Join-Path ([Environment]::GetFolderPath('Programs')) $n)
}
Remove-Item -Force -Recurse -ErrorAction SilentlyContinue -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\diskscope'

New-Item -ItemType Directory -Force -Path $dest | Out-Null
foreach ($f in 'disksight-gui.exe', 'disksight.exe', 'uninstall.ps1') {
    Copy-Item -Force -Path (Join-Path $src $f) -Destination $dest
}

# Start menu shortcuts.
$shell = New-Object -ComObject WScript.Shell
foreach ($s in @(
    @{ Name = 'DiskSight Classic.lnk';    Exe = 'disksight-gui.exe'; Desc = 'Disk analyzer (classic app)' },
    @{ Name = 'DiskSight (terminal).lnk'; Exe = 'disksight.exe';     Desc = 'Disk analyzer in the terminal' }
)) {
    $lnk = $shell.CreateShortcut((Join-Path $menu $s.Name))
    $lnk.TargetPath       = Join-Path $dest $s.Exe
    $lnk.WorkingDirectory = $dest
    $lnk.IconLocation     = (Join-Path $dest 'disksight-gui.exe') + ',0'
    $lnk.Description      = $s.Desc
    $lnk.Save()
}

# Entry in Installed apps, so it can be removed like any other app.
$key = Join-Path $uninst 'disksight-classic'
New-Item -Force -Path $key | Out-Null
$sizeKb = [int]((Get-ChildItem $dest | Measure-Object -Property Length -Sum).Sum / 1KB)
$values = @{
    DisplayName     = 'DiskSight Classic'
    DisplayVersion  = $Version
    Publisher       = 'DiskSight'
    DisplayIcon     = (Join-Path $dest 'disksight-gui.exe')
    InstallLocation = $dest
    UninstallString = 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "' + (Join-Path $dest 'uninstall.ps1') + '"'
}
foreach ($k in $values.Keys) { Set-ItemProperty -Path $key -Name $k -Value $values[$k] }
Set-ItemProperty -Path $key -Name 'EstimatedSize' -Value $sizeKb -Type DWord
Set-ItemProperty -Path $key -Name 'NoModify' -Value 1 -Type DWord
Set-ItemProperty -Path $key -Name 'NoRepair' -Value 1 -Type DWord

Write-Host "DiskSight Classic $Version installed to $dest" -ForegroundColor Green
Write-Host 'Start it from the Start menu (DiskSight Classic). For health, surface scan and partitions, right-click it and choose Run as administrator.'
