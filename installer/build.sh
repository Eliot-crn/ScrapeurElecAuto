#!/bin/sh
# Construit l'installateur Windows depuis Linux : compilation croisée (cible x86_64-pc-windows-gnu), puis NSIS.
# Prérequis : rustup target add x86_64-pc-windows-gnu ; paquets mingw-w64 et nsis.
set -eu
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
cargo build --release --target x86_64-pc-windows-gnu
mkdir -p dist
makensis -V2 -DVERSION="$VERSION" -DEXE="$PWD/target/x86_64-pc-windows-gnu/release/AutoForumSearch.exe" \
  -DOUTDIR="$PWD/dist" installer/AutoForumSearch.nsi
echo "Installateur : dist/AutoForumSearch-Setup-$VERSION.exe"
