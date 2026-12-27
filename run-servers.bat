@echo off
rem Starts both servers, each in its own window.
start "ptts-ws-server" "%~dp0run-ws-server.bat"
start "ptts-openai-server" "%~dp0run-openai-server.bat"
