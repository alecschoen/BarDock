#!/usr/bin/env bash
# Builds BarDock and zips it for release.
#
#   Scripts/build.sh          both versions
#   Scripts/build.sh full     the self-contained one (includes .NET, ~75 MB)
#   Scripts/build.sh small    the one that needs the .NET 10 Desktop Runtime (~7 MB)
#
# The zips land in dist/ as BarDock-<version>.zip and BarDock-<version>-small.zip, each holding
# BarDock/BarDock.exe and BarDock/README.md. The version comes from <Version> in BarDock.csproj.
set -euo pipefail
cd "$(dirname "$0")/.."

which="${1:-all}"
version=$(sed -n 's:.*<Version>\([0-9]*\.[0-9]*\).*</Version>.*:\1:p' BarDock.csproj)
mkdir -p dist

zip_it() { # zip_it <publish dir> <zip name>
  python3 - "$1" "dist/$2" <<'PY'
import sys, zipfile
src, out = sys.argv[1], sys.argv[2]
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
    z.write(f"{src}/BarDock.exe", "BarDock/BarDock.exe")
    z.write("README.md", "BarDock/README.md")
PY
  echo "dist/$2"
}

if [[ "$which" == all || "$which" == full ]]; then
  rm -rf obj bin
  dotnet publish -c Release -r win-x64 --self-contained \
    -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=true \
    -p:EnableCompressionInSingleFile=true -p:DebugType=none -o out/full
  zip_it out/full "BarDock-$version.zip"
fi

if [[ "$which" == all || "$which" == small ]]; then
  rm -rf obj bin
  dotnet publish -c Release -r win-x64 -p:SelfContained=false \
    -p:PublishSingleFile=true -p:DebugType=none -o out/small
  zip_it out/small "BarDock-$version-small.zip"
fi
