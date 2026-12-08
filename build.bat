@echo off
rem Build FlashMonitors.exe. Run from this folder. Needs Rust: https://rustup.rs
cd /d "%~dp0"
cargo build --release
if errorlevel 1 (
  echo.
  echo Build failed - copy the errors above and send them over.
  pause
  exit /b 1
)
if not exist dist mkdir dist
copy /y target\release\FlashMonitors.exe dist\FlashMonitors.exe >nul
echo.
echo Built dist\FlashMonitors.exe
pause
