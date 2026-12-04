#!/usr/bin/env bash
# Installs every macOS pack and does one real job with each (CI, macos.yml).
# Goes through all of them before failing, so one run shows every problem.
set -u
cli=$(ls target/debug/mory-cli target/debug/morytools-cli 2>/dev/null | head -1)
packs="$HOME/Library/Application Support/morytools/packs"
work=$(mktemp -d)
failed=0
check() {
  local name=$1
  shift
  if "$@" > "$work/log" 2>&1; then
    echo "ok      $name"
  else
    echo "FAILED  $name"
    tail -5 "$work/log"
    failed=1
  fi
}
for id in ffmpeg realesrgan yt-dlp deno pandoc onnxruntime birefnet sam2 ghostscript libreoffice calibre inkscape mupdf ocr-eng; do
  check "install $id" "$cli" pack download "$id"
done
bin="$packs/ffmpeg/bin"
check "ffmpeg starts" "$bin/ffmpeg" -version
check "yt-dlp starts" "$packs/yt-dlp/bin/yt-dlp" --version
check "deno starts" "$packs/deno/bin/deno" --version
check "pandoc starts" "$packs/pandoc/bin/pandoc" --version
"$bin/ffmpeg" -v error -f lavfi -i testsrc2=s=320x240:d=2:r=30 -f lavfi -i sine=d=2 \
  -c:v libx264 -b:v 4M -c:a aac -b:a 256k "$work/a.mp4"
"$bin/ffmpeg" -v error -i "$work/a.mp4" -frames:v 1 "$work/a.png"
"$bin/ffmpeg" -v error -i "$work/a.mp4" -c:v libsvtav1 -preset 10 -crf 10 -c:a copy "$work/av1.mp4"
check "compress h264" "$cli" compress "$work/a.mp4" --strength 80 -o "$work/c.mp4"
check "compress av1" "$cli" compress "$work/av1.mp4" --strength 90 -o "$work/c-av1.mp4"
check "crop video" "$cli" crop "$work/a.mp4" --half -o "$work/half.mp4"
check "convert to webm" "$cli" convert "$work/a.mp4" webm -o "$work/a.webm"
check "convert to mp3" "$cli" convert "$work/a.mp4" mp3 -o "$work/a.mp3"
check "convert to gif" "$cli" convert "$work/a.mp4" gif -o "$work/a.gif"
check "upscale" "$cli" upscale "$work/a.png" --scale 2 -o "$work/up.png"
check "remove background" "$cli" nobg "$work/a.png" -o "$work/nobg.png"
# The same on a real subject, and the brush (SAM 2). On the CPU, as in the app.
"$bin/ffmpeg" -v error -i docs/media/removebg.gif -vf crop=442:294:235:203 -frames:v 1 "$work/subject.png"
MORY_TEST_IMAGE="$work/subject.png" MORY_TEST_SAM="$packs/sam2/models" MORY_TEST_OUT="$work/brush"   MORY_TEST_FULL=0 MORY_TEST_STROKES='[{"keep":true,"size":20,"points":[[200,150],[260,200]]}]'   check "remove background brush" cargo test -p mory-tools --lib real_brush -- --ignored --nocapture
grep -vE "Compiling|Finished|Running" "$work/log" | tail -12
soffice="$packs/libreoffice/LibreOffice.app/Contents/MacOS/soffice"
check "gs starts" "$packs/ghostscript/bin/gs" --version
check "soffice starts" "$soffice" --version
check "ebook-convert starts" "$packs/calibre/calibre.app/Contents/MacOS/ebook-convert" --version
check "inkscape starts" "$packs/inkscape/Inkscape.app/Contents/MacOS/inkscape" --version
for a in libreoffice/LibreOffice calibre/calibre inkscape/Inkscape; do
  check "signature of $a" codesign --verify --deep "$packs/$a.app"
done
echo '<html><head><title>Test</title></head><body><h1>Hello</h1><p>Some text of the page.</p></body></html>' > "$work/d.html"
cat > "$work/e.eps" <<'EPS'
%!PS-Adobe-3.0 EPSF-3.0
%%BoundingBox: 0 0 100 100
1 0 0 setrgbcolor 10 10 80 80 rectfill showpage
EPS
echo '<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><rect x="10" y="10" width="80" height="80" fill="red"/></svg>' > "$work/v.svg"
to() { check "$1 to $2" "$cli" convert "$work/$1" "${2##*.}" -o "$work/$2"; }
to d.html d.docx
to d.docx d.pdf
to d.docx d.dbk
to d.docx d.epub
to d.epub d.mobi
to d.epub book.pdf
to e.eps e.pdf
to e.eps e.png
to v.svg v.pdf
to v.svg v.emf
to e.eps e.svg
to d.pdf page.png
to page.png scan.pdf
check "pdf info" "$cli" pdf info "$work/d.pdf"
check "pdf merge" "$cli" pdf merge "$work/d.pdf" "$work/scan.pdf" -o "$work/m.pdf"
check "pdf numbers" "$cli" pdf numbers "$work/d.pdf" -o "$work/num.pdf"
check "pdf/a" "$cli" pdf pdfa "$work/d.pdf" -o "$work/pdfa.pdf"
check "pdf ocr" "$cli" pdf ocr "$work/scan.pdf" -o "$work/ocr.pdf"
to ocr.pdf ocr.txt
check "ocr found the text" grep -qi hello "$work/ocr.txt"
# The rest of PDF Editor's operations, all through our mutool (edit.js included).
check "pdf compare" "$cli" pdf compare "$work/d.pdf" "$work/ocr.pdf"
check "pdf pages" "$cli" pdf pages "$work/m.pdf" --keep 2,1 -o "$work/pages.pdf"
check "pdf rotate" "$cli" pdf rotate "$work/m.pdf" 90 --pages 1 -o "$work/rot.pdf"
check "pdf split" "$cli" pdf split "$work/m.pdf" --each -o "$work/split"
check "pdf compress" "$cli" pdf compress "$work/scan.pdf" -o "$work/small.pdf"
check "pdf repair" "$cli" pdf repair "$work/d.pdf" -o "$work/rep.pdf"
check "pdf protect" "$cli" pdf protect "$work/d.pdf" --user abc --owner def -o "$work/locked.pdf"
check "pdf unlock" "$cli" pdf unlock "$work/locked.pdf" --password def -o "$work/open.pdf"
check "pdf watermark" "$cli" pdf watermark "$work/d.pdf" --text DRAFT --tile -o "$work/wm.pdf"
check "pdf crop" "$cli" pdf crop "$work/d.pdf" --rect 0.1,0.1,0.9,0.9 -o "$work/crop.pdf"
check "pdf redact" "$cli" pdf redact "$work/d.pdf" --area 1,50,50,200,60 -o "$work/red.pdf"
to red.pdf red.txt
for e in h264_videotoolbox hevc_videotoolbox; do
  if "$bin/ffmpeg" -v error -y -i "$work/a.mp4" -c:v $e -allow_sw 0 -q:v 60 "$work/$e.mp4"; then echo "info    $e works"; else echo "info    $e: no hardware here"; fi
done
# Downloader: yt-dlp with our Deno and FFmpeg reads and saves one short video (19 s),
# video and sound. YouTube often refuses data-centre addresses, so this is info, not a check.
if MORY_TEST_URLS="https://www.youtube.com/watch?v=jNQXAC9IVRw" cargo test -q -p mory-tools --lib real_links -- --ignored --nocapture > "$work/dl.log" 2>&1; then
  echo "info    downloader:"; grep -E "^https|^  " "$work/dl.log" | head -6
else
  echo "info    downloader failed here:"; grep -vE "Compiling|Finished|Running" "$work/dl.log" | grep -v "^$" | tail -14
fi
# Which q:v of VideoToolbox matches the CPU's quality per strength (numbers, not a pass or fail).
bash tools/mac-videotoolbox-quality.sh target/vt-quality "$bin/ffmpeg" || echo "info    the VideoToolbox measurement did not finish"
ls -la "$work"
exit $failed
