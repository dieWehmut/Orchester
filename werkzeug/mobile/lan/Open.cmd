@echo off
setlocal
cd /d "%~dp0"
title Orchester - Android LAN
call :run start
if errorlevel 1 goto failed
echo.
echo Use a trusted LAN. These codes grant control of your computer.
echo Do not share codes, screenshots or tokens.
echo.
call :run codes
:menu
echo.
echo   1. Show addresses and codes
echo   2. New Orchester code
echo   3. Restart Entwurf to renew code (disconnects its current sessions)
echo   4. New Selbstlauf code
echo   5. Enable scoped Windows firewall rules (administrator)
echo   6. Stop mobile services
echo   7. Remove these two firewall rules (administrator)
echo   0. Close this window and keep services running
echo.
choice /c 12345670 /n /m "Select: "
set "option=%errorlevel%"
if "%option%"=="8" goto done
cls
if "%option%"=="1" (
 call :run status
 call :run codes
)
if "%option%"=="2" call :run refresh Orchester
if "%option%"=="3" call :run refresh Entwurf
if "%option%"=="4" call :run refresh Selbstlauf
if "%option%"=="5" call :run firewall
if "%option%"=="6" (
 call :run stop
 pause
 goto done
)
if "%option%"=="7" call :run remove-firewall
goto menu
:run
powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File "%~dp0Android-LAN.ps1" %*
exit /b %errorlevel%
:failed
echo Check the WSL hosts and Windows port availability.
pause
:done
cls
endlocal
