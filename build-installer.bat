@echo off
rem Build the Flash Monitors setup wizard: dist\FlashMonitors-Setup-<version>.exe
rem Run from this folder. Needs Rust (https://rustup.rs) - nothing else.
rem
rem The setup is one file: FlashMonitorsSetup.exe with FlashMonitors.exe packed inside it.
rem It finds and replaces older versions (this setup, the older Inno setup, the .msi,
rem GameMonitor) and keeps your settings.
setlocal
cd /d "%~dp0"

set "VERSION="
for /f "tokens=2 delims== " %%V in ('findstr /b /c:"version" Cargo.toml') do if not defined VERSION set "VERSION=%%~V"
if not defined VERSION set VERSION=1.0.2

echo === Building Flash Monitors %VERSION% and its setup ===
cargo build --release --bin FlashMonitors --bin FlashMonitorsSetup
if errorlevel 1 goto failed

echo === Packing the setup ===
if not exist dist mkdir dist
set "OUT=dist\FlashMonitors-Setup-%VERSION%.exe"
if exist "%OUT%" del /f /q "%OUT%"
start "" /wait "target\release\FlashMonitorsSetup.exe" --pack "target\release\FlashMonitors.exe" "%OUT%"
if errorlevel 1 goto failed
if not exist "%OUT%" goto failed

copy /y target\release\FlashMonitors.exe dist\FlashMonitors.exe >nul
echo.
echo Built %OUT%
echo   - double-click it to install or update (no admin needed)
echo   - add --silent to update without the wizard
pause
exit /b 0

:failed
echo.
echo Build failed - copy the errors above and send them over.
pause
exit /b 1
