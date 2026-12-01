@echo off
rem The panel with a player's choices (scripts\panel.ps1), which starts Play-VIctory.cmd with them.
start "" powershell -NoProfile -ExecutionPolicy Bypass -STA -WindowStyle Hidden -File "%~dp0scripts\panel.ps1"
