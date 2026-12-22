# Starts the built server and exercises the shell and job tools over HTTP.
$ErrorActionPreference = "Stop"
$env:MCP_TOKEN = "smoke-test-token-0123456789abcdef0123"
$env:MCP_PORT = "8799"
$server = Start-Process ./target/release/termux-rust-mcp1.exe -PassThru -NoNewWindow
function Call($name, $arguments) {
  $body = @{ jsonrpc = "2.0"; id = 1; method = "tools/call"; params = @{ name = $name; arguments = $arguments } } | ConvertTo-Json -Depth 6
  $r = Invoke-RestMethod -Uri "http://127.0.0.1:8799/mcp" -Method Post -ContentType "application/json" -Headers @{ Authorization = "Bearer $env:MCP_TOKEN" } -Body $body
  if ($r.error -or $r.result.isError) { throw "$name failed: $($r | ConvertTo-Json -Depth 6)" }
  return $r.result.content[0].text
}
function Expect($text, $pattern) { Write-Host $text; if ($text -notmatch $pattern) { throw "expected $pattern" } }
try {
  Start-Sleep 3
  Expect (Call "exec" @{ command = 'echo "a b"' }) '"a b"'
  Expect (Call "run_diagnostic" @{ command = "pwd" }) ':\\'
  Expect (Call "job_start" @{ command = "ping -n 30 127.0.0.1" }) 'Started job'
  Expect (Call "job_list" @{}) 'running'
  Expect (Call "job_kill" @{ id = 1 }) 'Stopped'
  Expect (Call "job_list" @{}) 'killed'
} finally { Stop-Process -Id $server.Id -Force }
