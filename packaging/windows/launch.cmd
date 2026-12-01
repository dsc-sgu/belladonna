@echo off
setlocal
if not defined PLAYWRIGHT_DRIVER_PATH set "PLAYWRIGHT_DRIVER_PATH=%~dp0playwright"
if not defined PLAYWRIGHT_BROWSERS_PATH set "PLAYWRIGHT_BROWSERS_PATH=%~dp0browsers"
"%~dp0%~n0.exe" %*
exit /b %errorlevel%
