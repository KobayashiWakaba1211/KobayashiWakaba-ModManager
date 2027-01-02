@echo off
setlocal
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
set "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9223"
cd /d "F:\projects\endfield-mod-manager"
npm run tauri dev
if errorlevel 1 pause
endlocal
