@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "ERRORLEVEL="
pushd "%~dp0" || exit /b 15
echo Start LifeOS.exe in this folder and check that recording is on.
echo Use the desktop normally for 120 seconds. Keep rewind closed.
echo Check both displays and OCR. LifeOS.exe uses your usual history.
echo The sampler reads process counters only.
if not exist ".\LifeOS-QA.exe" goto missing
".\LifeOS-QA.exe" --background
set "result=%ERRORLEVEL%"
if not "%result%"=="0" goto failed
if not exist ".\LifeOS-100-rc2-background.html" goto noReport
echo Saved LifeOS-100-rc2-background.html
if /i not "%~1"=="--quiet" start "" ".\LifeOS-100-rc2-background.html"
goto done

:missing
echo Extract the full Hardware-QA zip before running this script.
set "result=2"
goto failed

:noReport
set "result=15"

:failed
echo Test stopped with code %result%. No new report.
if "%result%"=="10" echo Start LifeOS.exe from this folder first.
if "%result%"=="11" echo Multiple LifeOS instances found.
if "%result%"=="12" echo Cannot read process counters.
if "%result%"=="13" echo LifeOS exited during the test.
if "%result%"=="14" echo Sampling interrupted. Keep the PC awake and retry.
if "%result%"=="15" echo Cannot save the report. Use a writable folder.
if "%result%"=="16" echo Unexpected measurement error.
if /i not "%~1"=="--quiet" pause

:done
popd
exit /b %result%
