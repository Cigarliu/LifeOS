@echo off
setlocal EnableExtensions DisableDelayedExpansion
pushd "%~dp0" || exit /b 15
powershell.exe -NoProfile -ExecutionPolicy Bypass -File ".\continuity.ps1"
set "rc=%ERRORLEVEL%"
echo.
pause
popd
exit /b %rc%
