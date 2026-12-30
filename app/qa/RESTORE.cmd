@echo off
setlocal
pushd "%~dp0" || exit /b 1
start "" /wait ".\LifeOS.exe" --recover-archive
set "rc=%errorlevel%"
popd
exit /b %rc%
