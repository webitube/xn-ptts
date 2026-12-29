@echo off
setlocal
rem Launches the OpenAI-compatible server (TTS) on http://127.0.0.1:8880
rem using the CUDA build (f32 weights on the GPU) and the local models.
rem Build it first with build-windows-cuda.bat.
rem Override any setting by defining the matching environment variable first,
rem or pass extra flags after the script name.

set "ROOT=%~dp0"
set "ROOT=%ROOT:~0,-1%"

set "EXE=%ROOT%\target\release\ptts-openai-server.exe"
if not exist "%EXE%" (
    echo %EXE% not found. Run build-windows-cuda.bat first.
    exit /b 1
)

if not defined CUDA_VERSION set "CUDA_VERSION=13.2"
set "CUDA_PATH=C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA\v%CUDA_VERSION%"
if exist "%CUDA_PATH%\bin\x64" set "PATH=%CUDA_PATH%\bin\x64;%PATH%"
if exist "%CUDA_PATH%\bin" set "PATH=%CUDA_PATH%\bin;%PATH%"

if not defined PTTS_MODEL set "PTTS_MODEL=%ROOT%\models\phonon-6.8m-en"
if not defined PTTS_QUANT set "PTTS_QUANT=f32"
if not defined PTTS_LANG set "PTTS_LANG=en"
if not defined PTTS_VOICE_CATALOG set "PTTS_VOICE_CATALOG=%ROOT%\models\phonon-voices"
if not defined PTTS_MODELS_DIR set "PTTS_MODELS_DIR=%ROOT%\models"
if not defined PTTS_ADDR set "PTTS_ADDR=127.0.0.1:8880"

rem The server loads the model before it binds, so poll the port until it
rem listens and only then open the default browser (120 s is plenty locally).
for /f "tokens=1,2 delims=:" %%a in ("%PTTS_ADDR%") do (set "BROWSER_HOST=%%a" & set "BROWSER_PORT=%%b")
if "%BROWSER_HOST%"=="0.0.0.0" set "BROWSER_HOST=127.0.0.1"
if not defined BROWSER_PORT set "BROWSER_PORT=8880"
start "" /min powershell -NoProfile -Command "$c=New-Object System.Net.Sockets.TcpClient; $t=(Get-Date).AddSeconds(120); while(-not $c.Connected -and (Get-Date) -lt $t){ try { $c.Connect('%BROWSER_HOST%',%BROWSER_PORT%) } catch {}; Start-Sleep -Milliseconds 250 }; if ($c.Connected) { Start-Process 'http://%BROWSER_HOST%:%BROWSER_PORT%/' } else { exit 1 }"

rem LAME DLL used for MP3 output.
set "PATH=%ROOT%\vendor\lame\bin;%PATH%"

echo OpenAI-compatible server (CUDA) on http://%PTTS_ADDR%  (model: %PTTS_MODEL%)
echo Web UI: http://%PTTS_ADDR%/
"%EXE%" %*
