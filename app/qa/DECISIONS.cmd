@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "ERRORLEVEL="
pushd "%~dp0" || exit /b 2
if not exist ".\LifeOS-Decisions.exe" goto missing
".\LifeOS-Decisions.exe" --wizard
set "result=%errorlevel%"
set "LIFEOS_LAB_KEY="
set "TYPESAFE_API_KEY="
if "%result%"=="0" goto show
if "%result%"=="3" goto show
pause
goto done
:show
if not exist ".\LifeOS-100-rc2-Decisions.html" goto missing
start "" ".\LifeOS-100-rc2-Decisions.html"
goto done
:missing
echo Check that the entire Hardware-QA package was extracted.
set "result=2"
pause
:done
popd
exit /b %result%
