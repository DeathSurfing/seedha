$ErrorActionPreference = "Stop"
$python = Join-Path $PSScriptRoot ".venv\Scripts\python.exe"
if (-not (Test-Path $python)) {
    throw "missing tools/system1/.venv; create it with: uv venv --python 3.11 tools/system1/.venv"
}
& $python (Join-Path $PSScriptRoot "server.py") @args
