# Runs the README install line from cmd in a throwaway profile, then starts the server it installed.
# The line is pointed at the exe just built; -Live runs it unchanged and expects the release to serve that exe.
param([switch]$Live)
$ErrorActionPreference = "Stop"
$env:MCP_PORT = "8798"
$env:USERPROFILE = "$PWD\target\install test $(Get-Random)"  # the space covers names like C:\Users\Jane Doe
$dir = "$env:USERPROFILE\.termux-mcp-win"
$exe = "$dir\termux-rust-mcp1.exe"
$built = "$PWD\target\release\termux-rust-mcp1.exe"
$site = "$PWD\target\install-site"
$line = (Select-String -Path README.md -Pattern "install.ps1 | iex" -SimpleMatch).Line.Trim()

function Expect($ok, $what) { if (-not $ok) { throw "expected: $what" }; Write-Host "ok: $what" }
function Install { $script:out = cmd /c "target\install-site\install.cmd 2>&1" | Out-String; Write-Host $out; return $LASTEXITCODE }
function Stop-Server { Get-Process termux-rust-mcp1 -ErrorAction SilentlyContinue | Where-Object Path -eq $exe | Stop-Process -Force; Start-Sleep 1 }

try {
  New-Item -ItemType Directory -Force $site | Out-Null
  if (-not $Live) {
    $local = "http://127.0.0.1:8800"
    Copy-Item $built "$site\termux-rust-mcp1-windows-x64.exe"
    (Get-Content install.ps1 -Raw) -replace 'https://github\.com/\S+/download', $local | Set-Content -Encoding Ascii "$site\install.ps1"
    $line = $line -replace 'https://raw\S+/main', $local
    $web = Start-Process python "-m http.server 8800 --bind 127.0.0.1 --directory `"$site`"" -PassThru -NoNewWindow
    Start-Sleep 3
  }
  Set-Content -Encoding Ascii "$site\install.cmd" "@$line"

  Expect ((Install) -eq 0) "install succeeds"
  Expect ((Get-FileHash $exe).Hash -eq (Get-FileHash $built).Hash) "the exe just built is installed"
  # CI machines have the Visual C++ runtime, so only this check notices an exe that fails on a clean PC.
  Expect (-not (Select-String -Path $exe -Pattern "VCRUNTIME140" -SimpleMatch -Quiet)) "exe does not need the Visual C++ runtime"

  $launcher = Get-Content "$dir\start.cmd" -Raw
  $token = [regex]::Match($launcher, "MCP_TOKEN=([0-9a-f]{64})\r\n").Groups[1].Value
  Expect $token "start.cmd has a token"
  Start-Process "$dir\start.cmd" -WindowStyle Hidden
  Start-Sleep 3
  $body = '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}'
  $reply = Invoke-RestMethod "http://127.0.0.1:8798/mcp" -Method Post -ContentType "application/json" -Headers @{ Authorization = "Bearer $token" } -Body $body
  Expect ($reply.result.serverInfo.name -eq "termux-rust-mcp1") "start.cmd starts a server that accepts the token"

  # PowerShell wraps long error lines anywhere, so compare without whitespace.
  Expect ((Install) -ne 0 -and ($out -replace '\s') -match "stopitandrunthisagain") "updating a running server fails with a clear message"
  Stop-Server
  Expect ((Install) -eq 0 -and (Get-Content "$dir\start.cmd" -Raw) -eq $launcher) "update keeps the token"
} catch {
  Write-Host "::error::Installer test: $("$_`n$out" -replace '\r?\n', '%0A')"
  exit 1
} finally {
  Stop-Server
  if ($web) { Stop-Process -Id $web.Id -Force }
}
