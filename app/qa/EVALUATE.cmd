@echo off
setlocal
pushd "%~dp0" || exit /b 2
if not exist LifeOS-QA.exe exit /b 2
echo Real model evaluation - 200 scored prompts, not 200 API calls.
echo The selected provider can receive multiple requests per prompt.
echo Charges may be significant. Use a provider spending limit first.
echo Only generated test conversations and artificial history are used.
echo Up to 30 prompts use generated black-and-white test images if
echo image input and access to history images are enabled for the model.
echo No desktop, personal history, custom instructions or preferences.
echo Stops after 90 minutes or 1.5M reported tokens between prompts.
echo Reported usage may be missing. This is not a billing cap.
echo This run will replace LifeOS-100-rc1-Eval.json in this folder.
choice /C YN /N /M "Send these synthetic prompts and test images now? [Y/N] "
if errorlevel 2 exit /b 1
if not errorlevel 1 exit /b 1
set "LIFEOS_EVAL_APPROVED=SYNTHETIC_200"
if exist LifeOS-100-rc1-Eval.json del /Q LifeOS-100-rc1-Eval.json
if exist LifeOS-100-rc1-Eval.json exit /b 2
echo Running. Report saved after each group of 10. Do not run two copies.
start "" /wait "%~dp0LifeOS-QA.exe" --agent-eval
set "code=%errorlevel%"
if not exist LifeOS-100-rc1-Eval.json (
 echo Missing report. Verify write access and test package version.
 pause
 exit /b 2
)
start "" notepad.exe "%~dp0LifeOS-100-rc1-Eval.json"
popd
exit /b %code%
