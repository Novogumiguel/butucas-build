@echo off
rem Prepares everything and opens the launcher (scripts\setup.ps1). Safe to run again.
chcp 65001 >nul
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\setup.ps1" %*
echo.
pause
