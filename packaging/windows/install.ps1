# diskscope installer: per-user, no administrator rights needed.
# Copies the apps to %LOCALAPPDATA%\Programs\diskscope, adds Start menu
# shortcuts and an entry in Settings > Apps > Installed apps.
$ErrorActionPreference = 'Stop'
$Version = '__VERSION__'
$src  = Split-Path -Parent $MyInvocation.MyCommand.Path
$dest = Join-Path $env:LOCALAPPDATA 'Programs\diskscope'

if (Get-Process -Name 'diskscope-gui', 'diskscope' -ErrorAction SilentlyContinue) {
    Write-Host 'Please close diskscope first, then run the installer again.' -ForegroundColor Yellow
    exit 1
}

New-Item -ItemType Directory -Force -Path $dest | Out-Null
foreach ($f in 'diskscope-gui.exe', 'diskscope.exe', 'uninstall.ps1') {
    Copy-Item -Force -Path (Join-Path $src $f) -Destination $dest
}

# Start menu shortcuts.
$menu = [Environment]::GetFolderPath('Programs')
$shell = New-Object -ComObject WScript.Shell
foreach ($s in @(
    @{ Name = 'diskscope.lnk';            Exe = 'diskscope-gui.exe'; Desc = 'Disk analyzer' },
    @{ Name = 'diskscope (terminal).lnk'; Exe = 'diskscope.exe';     Desc = 'Disk analyzer in the terminal' }
)) {
    $lnk = $shell.CreateShortcut((Join-Path $menu $s.Name))
    $lnk.TargetPath       = Join-Path $dest $s.Exe
    $lnk.WorkingDirectory = $dest
    $lnk.IconLocation     = (Join-Path $dest 'diskscope-gui.exe') + ',0'
    $lnk.Description      = $s.Desc
    $lnk.Save()
}

# Entry in Installed apps, so it can be removed like any other app.
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\diskscope'
New-Item -Force -Path $key | Out-Null
$sizeKb = [int]((Get-ChildItem $dest | Measure-Object -Property Length -Sum).Sum / 1KB)
$values = @{
    DisplayName     = 'diskscope'
    DisplayVersion  = $Version
    Publisher       = 'diskscope'
    DisplayIcon     = (Join-Path $dest 'diskscope-gui.exe')
    InstallLocation = $dest
    UninstallString = 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "' + (Join-Path $dest 'uninstall.ps1') + '"'
}
foreach ($k in $values.Keys) { Set-ItemProperty -Path $key -Name $k -Value $values[$k] }
Set-ItemProperty -Path $key -Name 'EstimatedSize' -Value $sizeKb -Type DWord
Set-ItemProperty -Path $key -Name 'NoModify' -Value 1 -Type DWord
Set-ItemProperty -Path $key -Name 'NoRepair' -Value 1 -Type DWord

Write-Host "diskscope $Version installed to $dest" -ForegroundColor Green
Write-Host 'Start it from the Start menu. For health, surface scan and partitions, right-click it and choose Run as administrator.'
