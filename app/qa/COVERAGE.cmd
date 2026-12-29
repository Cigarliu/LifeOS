@echo off
setlocal
pushd "%~dp0" || exit /b 2
echo Close LifeOS in the tray. Real dual desktop test, about 7 minutes. Esc to cancel.
start "" /wait "%~dp0LifeOS-QA.exe" --coverage
set "result=%errorlevel%"
if "%result%"=="0" (
  start "" "%~dp0LifeOS-060-coverage.html"
) else (
  echo Test stopped with code %result%. Code 4 means LifeOS is still running.
  echo 5: need two displays. 6: canceled. 7: display error. 8: interrupted capture. 9: report failed.
  pause
)
popd
exit /b %result%
