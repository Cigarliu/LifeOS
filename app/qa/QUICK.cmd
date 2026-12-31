@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "ERRORLEVEL="
pushd "%~dp0" || exit /b 2
echo Close LifeOS in the tray. Real dual desktop test, about 2 minutes. Esc to cancel.
echo Use two unrotated extended displays. This test uses DDA.
if not exist ".\LifeOS-QA.exe" (
  echo Extract the full Hardware-QA zip before running this script.
  if /i not "%~1"=="--quiet" pause
  popd
  exit /b 2
)
".\LifeOS-QA.exe" --quick-coverage
set "result=%errorlevel%"
if "%result%"=="0" (
  if /i not "%~1"=="--quiet" start "" ".\LifeOS-100-rc1-quick.html"
) else (
  echo Test stopped with code %result%. Code 4 means LifeOS is still running.
  echo 5: need two displays. 6: canceled. 7: display error. 8: interrupted capture. 9: report failed.
  echo 10: blocked by privacy settings. Close excluded applications and retry.
  if /i not "%~1"=="--quiet" pause
)
popd
exit /b %result%
