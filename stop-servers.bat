@echo off
setlocal
rem Stops the servers started by run-servers.bat or run-servers-cuda.bat.
rem With no argument, stops both. Pass ws or openai to stop just one.

set "WHICH=%~1"
if /i "%WHICH%"=="" goto :both
if /i "%WHICH%"=="ws" goto :ws
if /i "%WHICH%"=="openai" goto :openai
echo Usage: %~nx0 [ws^|openai]
exit /b 1

:both
set "RC=0"
call :stop ptts-ws-server.exe "WebSocket server" || set "RC=1"
call :stop ptts-openai-server.exe "OpenAI server" || set "RC=1"
exit /b %RC%

:ws
call :stop ptts-ws-server.exe "WebSocket server"
exit /b %ERRORLEVEL%

:openai
call :stop ptts-openai-server.exe "OpenAI server"
exit /b %ERRORLEVEL%

:stop
tasklist /FI "IMAGENAME eq %~1" 2>nul | "%SystemRoot%\System32\findstr.exe" /i /c:"%~1" >nul
if errorlevel 1 goto :not_running
taskkill /F /IM %~1 >nul 2>&1
if errorlevel 1 goto :failed
echo Stopped %~2 (%~1).
exit /b 0

:not_running
echo %~2 (%~1) is not running.
exit /b 0

:failed
echo Could not stop %~2 (%~1).
exit /b 1
