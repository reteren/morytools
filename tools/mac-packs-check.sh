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
for id in ffmpeg realesrgan yt-dlp deno pandoc onnxruntime birefnet; do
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
ls -la "$work"
exit $failed
