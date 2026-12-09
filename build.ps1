# Builds dist\Sondar.exe: one file, no console window, the icon and assets inside.
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot
python -m pip install --quiet -r requirements.txt pyinstaller
python -m PyInstaller --noconfirm --clean --onefile --windowed `
    --name Sondar `
    --icon assets\icon.ico `
    --add-data "assets;assets" `
    --hidden-import pystray._win32 `
    --collect-submodules comtypes `
    sondar.py
Write-Host "Built $PSScriptRoot\dist\Sondar.exe"
