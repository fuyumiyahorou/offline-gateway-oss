@echo off
setlocal
cd /d "%~dp0.."
"%~dp0lsg-server.exe" --root "%CD%"
if errorlevel 1 pause
