@echo off
setlocal
rem Launches the WebSocket server (TTS) on ws://127.0.0.1:8080
rem using the models downloaded into this project.
rem Override PTTS_LANG or pass extra flags after the script name.

set "ROOT=%~dp0"
set "ROOT=%ROOT:~0,-1%"

set "EXE=%ROOT%\target\release\ptts-ws-server.exe"
if not exist "%EXE%" (
    echo %EXE% not found. Run build-windows.bat first.
    exit /b 1
)

if not defined PTTS_LANG set "PTTS_LANG=en"

echo WebSocket server on ws://127.0.0.1:8080  (model: %ROOT%\models\phonon-6.8m-en)
"%EXE%" ^
    --tts-model "%ROOT%\models\phonon-6.8m-en" ^
    --tts-quant q8 ^
    --lang %PTTS_LANG% ^
    --voice-catalog "%ROOT%\models\phonon-voices" ^
    --voice-dir "%ROOT%\models\voices" ^
    --addr 127.0.0.1:8080 ^
    %*
