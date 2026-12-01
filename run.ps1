# Start the JLC Nexus Cord server at http://localhost:3000
# Build output goes to %LOCALAPPDATA%\nexus-target (keeps antivirus/file-indexer locks away from the project folder).
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
$env:CARGO_TARGET_DIR = Join-Path $env:LOCALAPPDATA "nexus-target"
Set-Location $PSScriptRoot
cargo run --release
