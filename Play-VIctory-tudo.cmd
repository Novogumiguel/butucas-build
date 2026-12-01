@echo off
rem Play-VIctory.cmd with the whole set of scripts\tudo.cmd on (nothing in it was run in the game when it was written).
setlocal
set "VICTORY_TUDO=1"
call "%~dp0Play-VIctory.cmd" %*
exit /b %errorlevel%
