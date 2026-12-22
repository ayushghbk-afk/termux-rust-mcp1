# Installs termux-rust-mcp1 on Windows: downloads the latest prebuilt binary from GitHub Releases.
$ErrorActionPreference = "Stop"
$repo = "ayushghbk-afk/termux-rust-mcp1"
$dest = Join-Path $env:USERPROFILE ".termux-mcp-win"
New-Item -ItemType Directory -Force -Path $dest | Out-Null
$url = "https://github.com/$repo/releases/latest/download/termux-rust-mcp1-windows-x64.exe"
Invoke-WebRequest -Uri $url -OutFile (Join-Path $dest "termux-rust-mcp1.exe")
Write-Host "Installed to $dest. Run: $dest\termux-rust-mcp1.exe"
