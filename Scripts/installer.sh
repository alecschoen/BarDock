#!/usr/bin/env bash
# Builds the Windows installer (dist/BarDock-<version>-setup.exe) with Inno Setup 6 under Wine.
#
#   Scripts/installer.sh [<folder with BarDock.exe>] [<version>]
#
# The folder defaults to out/small (the build that needs the .NET 10 Desktop Runtime, made by
# `Scripts/build.sh small`); the version defaults to <Version> in BarDock.csproj, as build.sh does.
#
# Wine runs in its own prefix, ${XDG_CACHE_HOME:-~/.cache}/bardock-wine, never ~/.wine. The first run
# sets that prefix up and installs Inno Setup into it from the official download, checked against a
# pinned SHA-256. Later runs reuse it. Delete the folder to start over.
set -euo pipefail
cd "$(dirname "$0")/.."

src="${1:-out/small}"
version="${2:-$(sed -n 's:.*<Version>\([0-9.]*\)</Version>.*:\1:p' BarDock.csproj | sed 's:^\([0-9]*\.[0-9]*\)\.0$:\1:')}"

# Inno Setup 6, as linked from https://jrsoftware.org/isdl.php (the files are hosted on GitHub).
inno_version=6.7.4
inno_url="https://github.com/jrsoftware/issrc/releases/download/is-${inno_version//./_}/innosetup-$inno_version.exe"
inno_sha256=a549929319f9120716677c685535ca4671e4b937b5fdc87e2585f32d8eb30e8c
inno_size=10604576

[[ -f "$src/BarDock.exe" ]] || { echo "No BarDock.exe in $src (run Scripts/build.sh small first)" >&2; exit 1; }
[[ -f installer/BarDock.iss ]] || { echo "No installer/BarDock.iss" >&2; exit 1; }
[[ -n "$version" ]] || { echo "Couldn't read the version from BarDock.csproj" >&2; exit 1; }
command -v wine >/dev/null || { echo "Wine is needed (pacman -S wine, apt install wine, ...)" >&2; exit 1; }

export WINEPREFIX="${XDG_CACHE_HOME:-$HOME/.cache}/bardock-wine"
export WINEDEBUG=-all
# No Mono or Gecko prompts (Inno Setup needs neither), and no winemenubuilder: it would copy the prefix's
# file associations and shortcuts into your Linux desktop's menus.
export WINEDLLOVERRIDES="mscoree,mshtml=;winemenubuilder.exe=d"
iscc="$WINEPREFIX/drive_c/InnoSetup6/ISCC.exe"

if [[ ! -f "$WINEPREFIX/system.reg" ]]; then
  echo "Setting up a Wine prefix in $WINEPREFIX"
  mkdir -p "$WINEPREFIX"
  wineboot -i >/dev/null 2>&1
  wineserver -w
fi

if [[ ! -f "$iscc" ]]; then
  echo "Installing Inno Setup $inno_version into the Wine prefix"
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  curl -fsSL --proto '=https' --tlsv1.2 -o "$tmp/innosetup.exe" "$inno_url"
  size=$(stat -c %s "$tmp/innosetup.exe")
  [[ "$size" == "$inno_size" ]] || { echo "Inno Setup download is $size bytes, expected $inno_size" >&2; exit 1; }
  echo "$inno_sha256  $tmp/innosetup.exe" | sha256sum -c --quiet - \
    || { echo "Inno Setup download doesn't match its SHA-256; not running it" >&2; exit 1; }
  wine "$tmp/innosetup.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER /NOICONS \
    '/DIR=C:\InnoSetup6' >/dev/null 2>&1 || true
  wineserver -w
  [[ -f "$iscc" ]] || { echo "Inno Setup didn't install (no $iscc)" >&2; exit 1; }
fi

mkdir -p dist
wineboot >/dev/null 2>&1   # starts Wine's background processes quietly; they're chatty otherwise
wine "$iscc" /Q \
  "/DSourceDir=$(winepath -w "$(realpath "$src")")" \
  "/DAppVersion=$version" \
  "/O$(winepath -w "$(realpath dist)")" \
  "$(winepath -w "$(realpath installer/BarDock.iss)")"
echo "dist/BarDock-$version-setup.exe"
