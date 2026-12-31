@echo off
setlocal
pushd "%~dp0" || exit /b 2
echo Exit LifeOS from the tray first. Four isolated tests plus one optional driver check. No desktop capture.
start "" /wait "%~dp0LifeOS-QA.exe" --hevc-check
set "result=%errorlevel%"
if "%result%"=="0" goto report
if "%result%"=="2" goto report
echo Test did not produce a report. Error code %result%.
pause
goto end
:report
start "" notepad.exe "%~dp0LifeOS-100-rc1-HEVC.json"
:end
popd
exit /b %result%
