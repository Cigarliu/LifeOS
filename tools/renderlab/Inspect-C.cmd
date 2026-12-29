@echo off
setlocal
pushd "%~dp0" || exit /b 1
LifeOS-RenderLab.exe --inspect
if errorlevel 1 (
  echo The run stopped. Check the latest Run- folder and the console output.
  pause
  popd
  exit /b 1
)
popd
