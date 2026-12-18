@echo off
setlocal
pwsh.exe -NoProfile -File "%~dp0Sync-Assets.ps1" %*
set "rc=%errorlevel%"
if not "%rc%"=="0" echo Sync failed. Check the error above. Do not uninstall the app.
pause
exit /b %rc%
