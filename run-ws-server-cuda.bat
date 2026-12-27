@echo off
setlocal
rem Launches the WebSocket server (TTS) on ws://127.0.0.1:8080
rem using the CUDA build (f32 weights on the GPU) and the local models.
rem Build it first with build-windows-cuda.bat.
rem Override PTTS_LANG or pass extra flags after the script name.

set "ROOT=%~dp0"
set "ROOT=%ROOT:~0,-1%"

set "EXE=%ROOT%\target\release\ptts-ws-server.exe"
if not exist "%EXE%" (
    echo %EXE% not found. Run build-windows-cuda.bat first.
    exit /b 1
)

if not defined CUDA_VERSION set "CUDA_VERSION=13.2"
set "CUDA_PATH=C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA\v%CUDA_VERSION%"
if exist "%CUDA_PATH%\bin\x64" set "PATH=%CUDA_PATH%\bin\x64;%PATH%"
if exist "%CUDA_PATH%\bin" set "PATH=%CUDA_PATH%\bin;%PATH%"

if not defined PTTS_LANG set "PTTS_LANG=en"

echo WebSocket server (CUDA) on ws://127.0.0.1:8080  (model: %ROOT%\models\phonon-31m-en)
"%EXE%" ^
    --tts-model "%ROOT%\models\phonon-31m-en" ^
    --tts-quant f32 ^
    --lang %PTTS_LANG% ^
    --voice-catalog "%ROOT%\models\phonon-voices" ^
    --voice-dir "%ROOT%\models\voices" ^
    --addr 127.0.0.1:8080 ^
    %*
