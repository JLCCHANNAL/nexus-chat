# Put JLC Nexus Cord on the internet from this PC (free, no account needed).
# Starts the server, then a Cloudflare quick tunnel that prints a public https://....trycloudflare.com link.
# The link changes every time you run this, and the site is only up while this PC is on.
$ErrorActionPreference = "Stop"
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
$env:CARGO_TARGET_DIR = Join-Path $env:LOCALAPPDATA "nexus-target"
Set-Location $PSScriptRoot

$cloudflared = (Get-Command cloudflared -ErrorAction SilentlyContinue).Source
if (-not $cloudflared) { $cloudflared = "C:\Program Files (x86)\cloudflared\cloudflared.exe" }
if (-not (Test-Path $cloudflared)) {
  Write-Host "Installing cloudflared..."
  winget install --id Cloudflare.cloudflared -e --accept-source-agreements --accept-package-agreements
}

cargo build --release
$server = Start-Process -FilePath (Join-Path $env:CARGO_TARGET_DIR "release\nexus.exe") -WorkingDirectory $PSScriptRoot -PassThru -WindowStyle Minimized
Write-Host "Server started (PID $($server.Id)). Opening tunnel... look for the https://*.trycloudflare.com link below."
try {
  & $cloudflared tunnel --no-autoupdate --url http://localhost:3000
} finally {
  Stop-Process -Id $server.Id -ErrorAction SilentlyContinue
}
