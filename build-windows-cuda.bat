@echo off
setlocal
rem Builds both servers on Windows with the CUDA backend.
rem  - libopus is built from the vendored source in libopus_sys (OPUS_BUNDLED=1)
rem  - libmp3lame is linked from vendor\lame (DLL + import lib built with MSVC)
rem Requires: Rust toolchain, Visual Studio C++ build tools, CMake, CUDA toolkit 13.x.
rem Set CUDA_VERSION (e.g. 13.2) to pick an installed toolkit; defaults to 13.2.

set "ROOT=%~dp0"
set "ROOT=%ROOT:~0,-1%"

for /f "usebackq tokens=*" %%i in (`"%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "VSINSTALL=%%i"
if not defined VSINSTALL (
    echo Visual Studio C++ build tools not found.
    exit /b 1
)
call "%VSINSTALL%\VC\Auxiliary\Build\vcvars64.bat" >nul

if not defined CUDA_VERSION set "CUDA_VERSION=13.2"
set "CUDA_PATH=C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA\v%CUDA_VERSION%"
if not exist "%CUDA_PATH%\bin\nvcc.exe" (
    echo CUDA toolkit v%CUDA_VERSION% not found at %CUDA_PATH%.
    echo Set CUDA_VERSION to an installed toolkit, e.g. 13.2.
    exit /b 1
)
set "CUDA_HOME=%CUDA_PATH%"
set "PATH=%CUDA_PATH%\bin;%PATH%"
rem CUDA 13.x CCCL needs MSVC's conforming preprocessor and C++17.
set "CL=/Zc:preprocessor"
set "NVCC_APPEND_FLAGS=-std=c++17"

set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
set "OPUS_BUNDLED=1"
set "LIB=%ROOT%\vendor\lame\lib;%LIB%"

cd /d "%ROOT%"
cargo build --features cuda --release --locked -p ptts-ws-server -p ptts-openai-server
if errorlevel 1 exit /b 1

echo.
echo Built (CUDA):
echo   %ROOT%\target\release\ptts-ws-server.exe
echo   %ROOT%\target\release\ptts-openai-server.exe
