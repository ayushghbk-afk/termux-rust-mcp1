# Installs or updates termux-rust-mcp1 on Windows from the latest GitHub release.
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"  # the progress bar makes Windows PowerShell downloads very slow
$repo = "ayushghbk-afk/termux-rust-mcp1"
$dest = Join-Path $env:USERPROFILE ".termux-mcp-win"
$exe = Join-Path $dest "termux-rust-mcp1.exe"
$start = Join-Path $dest "start.cmd"
New-Item -ItemType Directory -Force -Path $dest | Out-Null

# Download beside the old exe, so a failed update leaves the working one in place.
$url = "https://github.com/$repo/releases/latest/download/termux-rust-mcp1-windows-x64.exe"
Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile "$exe.new"
try { Move-Item -Force "$exe.new" $exe }
catch { throw "Cannot replace $exe. If the server is running, stop it and run this again." }

# The server will not start without a secret token. Create it only once, so updates do not disconnect clients.
if (-not (Test-Path $start)) {
  $bytes = New-Object byte[] 32
  [Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($bytes)
  $token = -join ($bytes | ForEach-Object { $_.ToString("x2") })
  Set-Content -Encoding Ascii -Path $start -Value "@echo off", "set MCP_TOKEN=$token", '"%~dp0termux-rust-mcp1.exe"'
}

Write-Host "Installed. Start the server with:"
Write-Host "  `"$start`""
Write-Host "Your access token is the MCP_TOKEN value in that file."
