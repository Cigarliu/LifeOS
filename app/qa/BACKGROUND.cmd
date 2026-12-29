@echo off
setlocal
chcp 65001 >nul
pushd "%~dp0" || exit /b 15
echo 请先启动同目录的 LifeOS.exe 并确保正在记录，正常使用电脑，测试期间不要打开回溯。
echo 正在测量 120 秒的后台 CPU 和内存。不会截图、打开历史库或联网，无法判断录制状态。
start "" /wait "%~dp0LifeOS-QA.exe" --background
set "result=%errorlevel%"
if "%result%"=="0" (
  start "" "%~dp0LifeOS-051-background.html"
) else (
  echo 测量中止，未生成新报告，错误代码 %result%。
  echo 10 未找到同目录进程，11 匹配多个进程，12 无法读取进程计数器，13 进程已退出。
  echo 14 采样被睡眠或系统变化打断，15 无法写入报告，16 意外错误。
  pause
)
popd
exit /b %result%
