# OTTO X 开发启动:先起 Vite(5183),再起 Tauri 调试壳
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$env:PATH = "$env:USERPROFILE\.cargo\bin;" + $env:PATH

Write-Host "[1/2] Vite dev server :5183"
$vite = Start-Process -FilePath "pnpm" -ArgumentList "dev" -WorkingDirectory $root -PassThru -WindowStyle Hidden
Start-Sleep -Seconds 3

Write-Host "[2/2] Tauri debug shell"
Push-Location (Join-Path $root "src-tauri")
try { cargo run } finally { Pop-Location; if (-not $vite.HasExited) { Stop-Process -Id $vite.Id -Force } }
