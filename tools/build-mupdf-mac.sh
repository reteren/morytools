#!/usr/bin/env bash
# Builds MuPDF's mutool for macOS (arm64, with Tesseract) from Artifex's
# source and packs it as a morytools pack: target/mupdf-mac/mupdf-<version>.zip.
# Nobody publishes a mutool for a Mac that stands on its own (docs/MACOS.md).
set -euo pipefail
version=1.28.5
sha=98a5c10cda20c3992cdf76ff6b2a1149c32bd79cc796d3f703230b1185b7e934
out="$PWD/target/mupdf-mac"
rm -rf "$out"
mkdir -p "$out/pack/bin"
cd "$out"
curl -fsSLO "https://casper.mupdf.com/downloads/archive/mupdf-$version-source.tar.gz"
echo "$sha  mupdf-$version-source.tar.gz" | shasum -a 256 -c
tar -xzf "mupdf-$version-source.tar.gz"
cd "mupdf-$version-source"
export MACOSX_DEPLOYMENT_TARGET=13.0
# No libcrypto (PDF signatures): Homebrew's would be a library outside macOS.
make -j"$(sysctl -n hw.ncpu)" build=release tesseract=yes HAVE_LIBCRYPTO=no HAVE_GLUT=no HAVE_X11=no tools > "$out/build.log" 2>&1 || { tail -40 "$out/build.log"; exit 1; }
cp "$(find build -type f -name mutool | head -1)" "$out/pack/bin/mutool"
cp COPYING "$out/pack/LICENSE-MuPDF.txt"
cd "$out/pack"
strip -x bin/mutool
codesign --force --sign - bin/mutool
otool -L bin/mutool
# Only libraries of macOS itself.
if otool -L bin/mutool | tail -n +2 | grep -vE '^\s+/(usr/lib|System/Library)/'; then exit 1; fi
VERSION=$version python3 - <<'P'
import hashlib, json, os
names = ["bin/mutool", "LICENSE-MuPDF.txt"]
read = lambda n: open(n, "rb").read()
json.dump({
    "id": "mupdf", "version": os.environ["VERSION"],
    "files": [{"path": n, "sha256": hashlib.sha256(read(n)).hexdigest()} for n in names],
    "licenses": ["LICENSE-MuPDF.txt"], "size": sum(len(read(n)) for n in names),
}, open("pack.json", "w"), indent=2)
P
zip -q -X -r "../mupdf-$version.zip" pack.json LICENSE-MuPDF.txt bin
cd ..
shasum -a 256 "mupdf-$version.zip"
ls -l "mupdf-$version.zip"
