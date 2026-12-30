@echo off
setlocal
rem Local development only. Persistent data is outside the downloaded bundle.
if not defined LOCALAPPDATA (
  echo LOCALAPPDATA is not defined. Use a normal Windows user profile.
  exit /b 1
)
if not exist "%~dp0dao-web.exe" (
  echo DAO binary is missing. Extract the entire archive first.
  exit /b 1
)
where python.exe >nul 2>nul
if errorlevel 1 (
  echo Python 3 is required and must be available on PATH.
  exit /b 1
)
if /i "%~1"=="run" (
  python.exe "%~dp0scripts\local_pilot.py" --state "%LOCALAPPDATA%\DAO\pilot" %* --binary "%~dp0dao-web.exe"
) else (
  python.exe "%~dp0scripts\local_pilot.py" --state "%LOCALAPPDATA%\DAO\pilot" %*
)
exit /b %ERRORLEVEL%
