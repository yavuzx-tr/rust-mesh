# Build RustMesh for Windows and package:
#   dist\rustmesh-windows-x86_64.zip            (portable: rustmesh.exe + rustmesh-daemon.exe)
#   dist\rustmesh-setup-windows-x86_64.exe      (single-EXE installer embedding rustmesh.exe)
# Requirements: Rust (MSVC toolchain), CMake, Perl (Strawberry Perl, for vendored OpenSSL).
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root
$Dist = Join-Path $Root "dist"
$Name = "rustmesh-windows-x86_64"

Write-Host "==> $(rustc --version)"
Write-Host "==> Building release binaries (static CRT, fat LTO)"
$env:RUSTFLAGS = "-C target-feature=+crt-static"
cargo build --release --locked -p app-ui -p headless-daemon
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

Write-Host "==> Building installer with embedded rustmesh.exe"
$env:RUSTMESH_EMBED_EXE = (Resolve-Path "target\release\rustmesh.exe").Path
cargo build --release --locked -p rustmesh-setup
if ($LASTEXITCODE -ne 0) { throw "installer build failed" }

New-Item -ItemType Directory -Force -Path "$Dist\$Name" | Out-Null
Copy-Item target\release\rustmesh.exe, target\release\rustmesh-daemon.exe, README.md, LICENSE-MIT, LICENSE-APACHE "$Dist\$Name\"
& "$Dist\$Name\rustmesh.exe" --export-icons "$Dist\$Name\icons" | Out-Null
Compress-Archive -Force -Path "$Dist\$Name\*" -DestinationPath "$Dist\$Name.zip"
Copy-Item target\release\rustmesh-setup.exe "$Dist\rustmesh-setup-windows-x86_64.exe"
Get-FileHash "$Dist\$Name.zip", "$Dist\rustmesh-setup-windows-x86_64.exe" -Algorithm SHA256 | Format-Table -AutoSize
Write-Host "==> Done: $Dist"
