@echo off
setlocal
pushd "%~dp0" || exit /b 2
echo Real model test - 8 synthetic questions, using your enabled LifeOS provider.
echo No screen capture, private history, saved preferences or screenshots are used.
echo Network requests to the configured model may incur charges.
choice /C YN /N /M "Send synthetic test questions now? [Y/N] "
if errorlevel 2 exit /b 1
if not errorlevel 1 exit /b 1
if not exist LifeOS-QA.exe exit /b 2
if exist LifeOS-100-rc2-Agent.json del /Q LifeOS-100-rc2-Agent.json
if exist LifeOS-100-rc2-Agent.json exit /b 2
start "" /wait "%~dp0LifeOS-QA.exe" --agent-check
set "code=%errorlevel%"
if not exist LifeOS-100-rc2-Agent.json (
 echo Missing test report.
 pause
 exit /b 2
)
start "" notepad.exe "%~dp0LifeOS-100-rc2-Agent.json"
popd
exit /b %code%
