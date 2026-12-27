@echo off
rem Starts both CUDA servers, each in its own window.
start "ptts-ws-server (CUDA)" "%~dp0run-ws-server-cuda.bat"
start "ptts-openai-server (CUDA)" "%~dp0run-openai-server-cuda.bat"
