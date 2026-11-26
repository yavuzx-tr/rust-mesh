# One-line RustMesh installer for Windows (no administrator rights):
#   irm https://raw.githubusercontent.com/yavuzx-tr/rust-mesh/main/install.ps1 | iex
$ErrorActionPreference = "Stop"
$Repo = "yavuzx-tr/rust-mesh"
$Url = "https://github.com/$Repo/releases/latest/download/rustmesh-setup-windows-x86_64.exe"
$Out = Join-Path $env:TEMP "rustmesh-setup.exe"
Write-Host "==> Downloading the latest RustMesh installer"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
Invoke-WebRequest -Uri $Url -OutFile $Out -UseBasicParsing
Write-Host "==> Installing"
Start-Process -FilePath $Out -Wait
Remove-Item $Out -ErrorAction SilentlyContinue
Write-Host "==> Done. Start RustMesh from the Start menu."
