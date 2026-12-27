@echo off
setlocal
rem Builds both servers on Windows.
rem  - libopus is built from the vendored source in libopus_sys (OPUS_BUNDLED=1)
rem  - libmp3lame is linked from vendor\lame (DLL + import lib built with MSVC)
rem Requires: Rust toolchain, Visual Studio C++ build tools, CMake.

set "ROOT=%~dp0"
set "ROOT=%ROOT:~0,-1%"

for /f "usebackq tokens=*" %%i in (`"%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "VSINSTALL=%%i"
if not defined VSINSTALL (
    echo Visual Studio C++ build tools not found.
    exit /b 1
)
call "%VSINSTALL%\VC\Auxiliary\Build\vcvars64.bat" >nul

set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
set "OPUS_BUNDLED=1"
set "LIB=%ROOT%\vendor\lame\lib;%LIB%"

cd /d "%ROOT%"
cargo build --release --locked -p ptts-ws-server -p ptts-openai-server
if errorlevel 1 exit /b 1

echo.
echo Built:
echo   %ROOT%\target\release\ptts-ws-server.exe
echo   %ROOT%\target\release\ptts-openai-server.exe
