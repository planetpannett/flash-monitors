@echo off
rem Build the Flash Monitors installer (dist\FlashMonitors-<version>.msi). Run from this folder.
rem Needs Rust (https://rustup.rs) and the .NET SDK (for the WiX Toolset, installed below if missing).
setlocal
cd /d "%~dp0"
set VERSION=1.0.2
set WIXVER=5.0.2

echo === Building FlashMonitors.exe ===
cargo build --release
if errorlevel 1 goto failed

echo === Checking the WiX Toolset ===
rem A private copy of WiX 5 in .wix-tools (free, no sign-up). A global WiX 7 isn't used: v7
rem needs its maintenance-fee EULA accepted first.
set "WIXDIR=%~dp0.wix-tools"
if not exist "%WIXDIR%\wix.exe" (
  dotnet tool install wix --version %WIXVER% --tool-path "%WIXDIR%"
  if errorlevel 1 goto failed
)
"%WIXDIR%\wix.exe" extension add -g WixToolset.UI.wixext/%WIXVER%
if errorlevel 1 goto failed

echo === Building the installer ===
if not exist dist mkdir dist
"%WIXDIR%\wix.exe" build installer\FlashMonitors.wxs -arch x64 -ext WixToolset.UI.wixext/%WIXVER% ^
  -d Version=%VERSION% ^
  -d "ExePath=%~dp0target\release\FlashMonitors.exe" ^
  -d "IconPath=%~dp0icon.ico" ^
  -d "BannerBmp=%~dp0installer\banner.bmp" ^
  -d "DialogBmp=%~dp0installer\dialog.bmp" ^
  -o "dist\FlashMonitors-%VERSION%.msi"
if errorlevel 1 goto failed

copy /y target\release\FlashMonitors.exe dist\FlashMonitors.exe >nul
echo.
echo Built dist\FlashMonitors-%VERSION%.msi
pause
exit /b 0

:failed
echo.
echo Build failed - copy the errors above and send them over.
pause
exit /b 1
