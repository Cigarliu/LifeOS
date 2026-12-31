@echo off
setlocal
pushd "%~dp0"
echo Close LifeOS from the tray before running. This test shows real local playback.
echo Keep both displays connected. Press Esc to cancel. No screenshots or uploads.
start "" /wait "%~dp0LifeOS-QA.exe" --measure
set "result=%errorlevel%"
if "%result%"=="0" (
  start "" "%~dp0LifeOS-100-rc2-results.html"
) else (
  echo Test stopped with code %result%. Code 4 means LifeOS is still running.
  pause
)
popd
exit /b %result%
