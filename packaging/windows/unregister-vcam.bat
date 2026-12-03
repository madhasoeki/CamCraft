@echo off
setlocal
set "DLL_PATH=%~dp0camcraft_vcam_dshow.dll"

if not exist "%DLL_PATH%" (
    echo [CamCraft] Error: "%DLL_PATH%" not found next to this script.
    pause
    exit /b 1
)

net session >nul 2>&1
if %errorlevel% neq 0 (
    echo [CamCraft] Requesting Administrator privileges to unregister DirectShow Virtual Camera...
    powershell -NoProfile -Command "Start-Process -FilePath '%~f0' -Verb RunAs"
    exit /b %errorlevel%
)

regsvr32 /u "%DLL_PATH%"
exit /b %errorlevel%
