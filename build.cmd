@echo off
rem Builds bin\MicRing.exe with the C# compiler that ships with Windows (.NET Framework 4).
rem Nothing to install.
setlocal
cd /d "%~dp0"
set "FW=%WINDIR%\Microsoft.NET\Framework64\v4.0.30319"
set "CSC=%FW%\csc.exe"
if not exist "%CSC%" (
  echo Could not find %CSC%
  exit /b 1
)
if not exist bin mkdir bin
if not exist assets mkdir assets

if not exist assets\icon.ico (
  "%CSC%" /nologo /target:exe /nowarn:0649 /out:bin\MakeIcon.exe /r:System.Drawing.dll tools\MakeIcon.cs src\IconArt.cs src\RingArt.cs || exit /b 1
  bin\MakeIcon.exe assets\icon.ico assets\icon.png || exit /b 1
  del bin\MakeIcon.exe
)

"%CSC%" /nologo /target:winexe /platform:x64 /optimize+ /out:bin\MicRing.exe ^
  /win32icon:assets\icon.ico /win32manifest:src\app.manifest ^
  /r:System.Windows.Forms.dll /r:System.Drawing.dll /r:System.Security.dll /r:System.Web.Extensions.dll ^
  /r:"%FW%\WPF\UIAutomationClient.dll" /r:"%FW%\WPF\UIAutomationTypes.dll" /r:"%FW%\WPF\WindowsBase.dll" ^
  src\*.cs || exit /b 1

echo Built bin\MicRing.exe
