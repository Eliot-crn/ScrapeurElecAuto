@echo off
rem AutoForum Search - lancement (Windows) : double-cliquez sur ce fichier.
chcp 65001 >nul
cd /d "%~dp0"
where py >nul 2>nul && (set "PY=py -3") || (set "PY=python")
if not exist .venv\Scripts\python.exe (
  echo Premiere installation : creation de l'environnement Python...
  %PY% -m venv .venv || goto :nopython
  .venv\Scripts\python.exe -m pip install --upgrade pip >nul
  .venv\Scripts\python.exe -m pip install -r requirements.txt || goto :error
)
.venv\Scripts\python.exe app.py %*
if errorlevel 1 pause
goto :eof
:nopython
echo Python 3.9 ou plus recent est necessaire : https://www.python.org/downloads/ (cochez "Add python.exe to PATH").
pause
goto :eof
:error
echo Erreur pendant l'installation des dependances (connexion internet ?).
pause
