@echo off
setlocal
pushd "%~dp0" || exit /b 1
if not exist "LifeOS-Cold.exe" (
  echo Extract the entire ZIP first.
  pause
  exit /b 1
)
".\LifeOS-Cold.exe" %*
set "rc=%ERRORLEVEL%"
if not "%rc%"=="0" if not "%~1"=="--no-open" pause
popd
exit /b %rc%
