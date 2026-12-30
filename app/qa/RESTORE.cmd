@echo off
setlocal
pushd "%~dp0" || exit /b 1
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -STA -ExecutionPolicy Bypass -File ".\RESTORE.ps1"
set "rc=%errorlevel%"
popd
if not "%rc%"=="0" pause
exit /b %rc%
