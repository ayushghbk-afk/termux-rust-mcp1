# termux-rust-mcp1 (Windows)

Windows build of the Termux Rust MCP server.

## Install (CMD, one line)
    powershell -NoProfile -ExecutionPolicy Bypass -Command "irm https://raw.githubusercontent.com/ayushghbk-afk/termux-rust-mcp1/main/install.ps1 | iex"

## Run
`MCP_TOKEN` is required (random, at least 32 characters). In CMD:

    set MCP_TOKEN=put-your-own-long-random-secret-here
    %USERPROFILE%\.termux-mcp-win\termux-rust-mcp1.exe

It listens on 127.0.0.1:8765 (`MCP_PORT` to change). Endpoint: `/mcp` with `Authorization: Bearer <token>`.
`MCP_ALLOW_SHELL=0` disables shell tools. Skill installs from git need Git for Windows.

## Release
Push a tag like `v4.0.1-windows`; GitHub Actions builds, smoke-tests and attaches the exe to a release.

The browser tool is not included in this build.
