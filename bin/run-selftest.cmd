@echo off
cd /d "%~dp0"
rem Close a dock that is already open: politely first, then for certain.
call :close
del /q *-log.txt *report.txt crash-events.txt shot-*.bmp preview-*.bmp finished.txt > nul 2>&1
echo Running the self-tests, about three minutes in total.
echo Brightness, volume, dark mode and Bluetooth change for a moment and are put back.
echo Please leave the mouse and keyboard alone until this window says Finished...
for %%t in (shell dock) do (
  echo   %%t...
  marsa.exe --selftest-%%t
  call echo %%t exit code %%errorlevel%% >> marsa-log.txt
  call :close
)
rem Crash records of this program only.
wevtutil qe Application /c:2 /rd:true /f:text /q:"*[System[(EventID=1000)] and EventData[Data='marsa.exe']]" > crash-events.txt 2>&1
start "" marsa.exe
echo done > finished.txt
echo.
echo Finished. The dock is now running. You can close this window.
pause
exit /b

:close
rem shell.exe was its name until version 0.9.
taskkill /im marsa.exe > nul 2>&1
taskkill /im shell.exe > nul 2>&1
timeout /t 2 /nobreak > nul
taskkill /f /im marsa.exe > nul 2>&1
taskkill /f /im shell.exe > nul 2>&1
exit /b
