@echo off
setlocal
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "%~dp0Check-Startup.ps1"
if errorlevel 1 echo Cannot read startup status. Check Settings ^> Apps ^> Startup.
pause
