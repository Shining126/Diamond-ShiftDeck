$ErrorActionPreference = "SilentlyContinue"
Get-AppxPackage -Name "DiamondShiftDeck.Shell" | Remove-AppxPackage
& (Join-Path $PSScriptRoot "unregister-context-menu.ps1")
Write-Host "Menu contestuale moderno Windows 11 e voci classiche rimossi."
