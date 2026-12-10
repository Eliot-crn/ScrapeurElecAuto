@echo off
rem Construit l'installateur sous Windows. Prerequis : Rust (https://rustup.rs) et NSIS 3 (https://nsis.sourceforge.io).
setlocal
cd /d "%~dp0.."
set VERSION=
for /f "tokens=3" %%v in ('findstr /b /c:"version = " Cargo.toml') do if not defined VERSION set "VERSION=%%~v"
cargo build --release || exit /b 1
set "MAKENSIS=makensis"
where makensis >nul 2>nul || set "MAKENSIS=%ProgramFiles(x86)%\NSIS\makensis.exe"
if not exist dist mkdir dist
"%MAKENSIS%" /V2 /DVERSION=%VERSION% "/DEXE=%CD%\target\release\AutoForumSearch.exe" "/DOUTDIR=%CD%\dist" installer\AutoForumSearch.nsi || exit /b 1
echo Installateur : dist\AutoForumSearch-Setup-%VERSION%.exe
