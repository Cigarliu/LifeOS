@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "ERRORLEVEL="
pushd "%~dp0" || exit /b 2
set "mode=Menu"
set "reverse="
if /i "%~1"=="--quick" set "mode=Quick"
if /i "%~1"=="--full" set "mode=Full"
if /i "%~1"=="--stress" set "mode=Stress"
if /i "%~1"=="--all" set "mode=All"
if /i "%~1"=="--reverse" set "reverse=-Reverse"
if /i "%~2"=="--reverse" set "reverse=-Reverse"
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -ExecutionPolicy Bypass -File ".\Compare.ps1" -Mode %mode% %reverse%
set "result=%errorlevel%"
if not "%result%"=="0" pause
popd
exit /b %result%
