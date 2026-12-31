@echo off
setlocal
pushd "%~dp0" || exit /b 2
echo Close LifeOS in the tray. Synthetic dual 1080p test, 100 opens. Esc to cancel.
start "" /wait "%~dp0LifeOS-QA.exe" --stress
set "result=%errorlevel%"
if "%result%"=="0" (
  start "" "%~dp0LifeOS-100-rc1-stress.html"
) else (
  echo Test stopped with code %result%. Code 4 means LifeOS is still running.
  pause
)
popd
exit /b %result%
