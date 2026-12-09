@echo off
rem Builds bin\MicRing.exe: cargo build, then the icon, manifest and version info are stamped in.
setlocal
cd /d "%~dp0"
set CARGO=cargo
where cargo >nul 2>nul || set CARGO=%USERPROFILE%\.cargo\bin\cargo.exe
"%CARGO%" build --release || exit /b 1
if not exist bin mkdir bin
copy /y target\release\micring.exe bin\MicRing.exe >nul || exit /b 1
target\release\stamp.exe bin\MicRing.exe assets\icon.ico assets\app.manifest 2.0.0 || exit /b 1
for %%F in (bin\MicRing.exe) do echo bin\MicRing.exe  %%~zF bytes
