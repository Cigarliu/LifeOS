@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "ERRORLEVEL="
pushd "%~dp0" || exit /b 2
if not exist ".\LifeOS-QA.exe" goto missing
echo Read the latest 8 hours of your LifeOS history in a read-only snapshot.
echo Only aggregate counts, durations and query timings are saved in this folder.
echo No app names, timestamps, OCR text or images are exported. No network calls.
echo This will replace any existing LifeOS-100-rc2-Activity.html in this folder.
"%SystemRoot%\System32\choice.exe" /C YN /N /M "Run the local activity check? [Y/N] "
if errorlevel 2 goto declined
if not errorlevel 1 goto declined
rem Only open a newly written report, even when Windows cannot start the EXE.
if exist ".\LifeOS-100-rc2-Activity.html\" goto blocked
if exist ".\LifeOS-100-rc2-Activity.html" del /q ".\LifeOS-100-rc2-Activity.html"
if exist ".\LifeOS-100-rc2-Activity.html" goto blocked
start "" /wait ".\LifeOS-QA.exe" --activity-check
set "result=%ERRORLEVEL%"
if "%result%"=="0" goto report
if "%result%"=="3" goto report
if "%result%"=="5" goto report
if "%result%"=="2" echo Cannot open the active history read-only. Check your recording folder.
if "%result%"=="9" echo Cannot save the report. Use a writable folder.
echo No new report. Exit code %result%.
pause
goto done

:report
if not exist ".\LifeOS-100-rc2-Activity.html" goto missingReport
if "%result%"=="3" echo The scan reached its limit. Results are partial.
if "%result%"=="5" echo No usable history in the selected interval.
echo Saved LifeOS-100-rc2-Activity.html
start "" ".\LifeOS-100-rc2-Activity.html"
goto done

:missing
echo Extract the full Hardware-QA zip before running this script.
set "result=2"
pause
goto done

:blocked
echo Unable to replace the previous report. Check folder permissions.
set "result=9"
pause
goto done

:missingReport
echo The expected activity report was not found.
set "result=9"
pause
goto done

:declined
set "result=1"

:done
popd
exit /b %result%
