@echo off
setlocal
if not exist "%~dp0vvc\vvencapp.exe" goto missing
if not exist "%~dp0vvc\vvdecapp.exe" goto missing
set "LIFEOS_VVENC=%~dp0vvc\vvencapp.exe"
set "LIFEOS_VVDEC=%~dp0vvc\vvdecapp.exe"
"%~dp0RUN.cmd" %*
:missing
echo Optional VVC kit is missing. See research.md or use RUN.cmd.
pause
exit /b 1
