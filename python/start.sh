#!/usr/bin/env bash
# AutoForum Search — lancement (Linux / macOS)
set -e
cd "$(dirname "$0")"
PY=python3
command -v "$PY" >/dev/null 2>&1 || PY=python
if [ ! -d .venv ]; then
  echo "Première installation : création de l'environnement Python…"
  "$PY" -m venv .venv
  .venv/bin/python -m pip install --upgrade pip >/dev/null
  .venv/bin/python -m pip install -r requirements.txt
fi
exec .venv/bin/python app.py "$@"
