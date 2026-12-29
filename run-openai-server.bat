@echo off
setlocal
rem Launches the OpenAI-compatible server (TTS) on http://127.0.0.1:8880
rem using the models downloaded into this project.
rem Override any setting by defining the matching environment variable first,
rem or pass extra flags after the script name.

set "ROOT=%~dp0"
set "ROOT=%ROOT:~0,-1%"

set "EXE=%ROOT%\target\release\ptts-openai-server.exe"
if not exist "%EXE%" (
    echo %EXE% not found. Run build-windows.bat first.
    exit /b 1
)

if not defined PTTS_MODEL set "PTTS_MODEL=%ROOT%\models\phonon-6.8m-en"
if not defined PTTS_QUANT set "PTTS_QUANT=q8"
if not defined PTTS_LANG set "PTTS_LANG=en"
if not defined PTTS_VOICE_CATALOG set "PTTS_VOICE_CATALOG=%ROOT%\models\phonon-voices"
if not defined PTTS_MODELS_DIR set "PTTS_MODELS_DIR=%ROOT%\models"
if not defined PTTS_ADDR set "PTTS_ADDR=127.0.0.1:8880"

rem LAME DLL used for MP3 output.
set "PATH=%ROOT%\vendor\lame\bin;%PATH%"

echo OpenAI-compatible server on http://%PTTS_ADDR%  (model: %PTTS_MODEL%)
echo Web UI: http://%PTTS_ADDR%/
"%EXE%" %*
