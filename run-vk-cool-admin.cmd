@echo off
setlocal
set "EXE=%~dp0src-tauri\target\release\vk-cool-lite.exe"
powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "Start-Process -FilePath (Get-Item -LiteralPath '%EXE%').FullName -WorkingDirectory (Split-Path -LiteralPath '%EXE%') -Verb RunAs"
endlocal