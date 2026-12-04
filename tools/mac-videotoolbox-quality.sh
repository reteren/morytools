#!/usr/bin/env bash
# Measures VideoToolbox against the CPU encoders on the same clips (CI, job
# "packs"; docs/MACOS.md, stage 4): for each strength of Compress the CPU's
# CRF gives some quality (SSIM against the source) and size; which `-q:v` of
# h264_videotoolbox / hevc_videotoolbox gives the same quality? The table and
# the q:v it suggests per strength go to stdout and to $1/vt-quality.json.
#
#   bash tools/mac-videotoolbox-quality.sh <out dir> <ffmpeg>
set -u
out=$1
ffmpeg=$2
mkdir -p "$out"
work=$(mktemp -d)

# Two kinds of picture: grainy, detailed motion (like a camera) and a screen recording.
"$ffmpeg" -v error -f lavfi -i "mandelbrot=s=1280x720:r=30" -t 6 \
  -vf "noise=alls=10:allf=t+u,format=yuv420p" -c:v libx264 -preset veryfast -crf 8 "$work/camera.mp4"
"$ffmpeg" -v error -i docs/media/editor.gif -t 6 \
  -vf "scale=trunc(iw/2)*2:trunc(ih/2)*2,fps=30,format=yuv420p" -c:v libx264 -preset veryfast -crf 8 "$work/screen.mp4"

ssim() { "$ffmpeg" -v info -i "$1" -i "$2" -lavfi "[0:v][1:v]ssim" -f null - 2>&1 | sed -n 's/.*All:\([0-9.]*\).*/\1/p' | tail -1; }
size() { stat -f %z "$1"; }

# The CPU's CRF per strength 0, 40, 100 (av/compress.rs, VideoCodec::quality).
# No associative arrays: the system bash of macOS is 3.2.
crf() { case $1 in h264-0) echo 18;; h264-40) echo 24;; h264-100) echo 32;; hevc-0) echo 22;; hevc-40) echo 28;; hevc-100) echo 36;; esac; }
cpu() { case $1 in h264) echo libx264;; hevc) echo libx265;; esac; }

echo "[" > "$out/vt-quality.json"
first=1
row() {
  [ $first = 1 ] || echo "," >> "$out/vt-quality.json"
  first=0
  printf '{"clip":"%s","codec":"%s","encoder":"%s","setting":"%s","ssim":%s,"bytes":%s,"seconds":%s}' "$@" >> "$out/vt-quality.json"
  printf '%-7s %-5s %-18s %-8s ssim %s  %8s bytes  %ss\n' "$@"
}
for clip in camera screen; do
  src="$work/$clip.mp4"
  for codec in h264 hevc; do
    for s in 0 40 100; do
      f="$work/$clip-$codec-cpu-$s.mp4"
      t0=$(date +%s)
      if "$ffmpeg" -v error -y -i "$src" -c:v "$(cpu $codec)" -preset medium -crf "$(crf $codec-$s)" -an "$f"; then
        row "$clip" "$codec" "$(cpu $codec)" "crf$(crf $codec-$s)/s$s" "$(ssim "$f" "$src")" "$(size "$f")" $(( $(date +%s) - t0 ))
      fi
    done
    for q in 30 35 40 45 50 55 60 65 70 75 80 85 90; do
      f="$work/$clip-$codec-vt-$q.mp4"
      t0=$(date +%s)
      if "$ffmpeg" -v error -y -i "$src" -c:v "${codec}_videotoolbox" -allow_sw 0 -q:v "$q" -an "$f"; then
        row "$clip" "$codec" "${codec}_videotoolbox" "q$q" "$(ssim "$f" "$src")" "$(size "$f")" $(( $(date +%s) - t0 ))
      else
        echo "$clip $codec videotoolbox q$q: no hardware encoder here"
      fi
    done
  done
done
echo "]" >> "$out/vt-quality.json"

# Per strength: the smallest q:v whose SSIM reaches the CPU's (the same quality or better).
python3 - "$out/vt-quality.json" <<'PY'
import json, sys
rows = json.load(open(sys.argv[1]))
for codec in ("h264", "hevc"):
    for s in ("0", "40", "100"):
        picks = []
        for clip in ("camera", "screen"):
            cpu = [r for r in rows if r["clip"] == clip and r["codec"] == codec and r["setting"].endswith("/s" + s)]
            vt = sorted((r for r in rows if r["clip"] == clip and r["codec"] == codec and r["encoder"].endswith("videotoolbox")), key=lambda r: int(r["setting"][1:]))
            if not cpu or not vt:
                continue
            want = cpu[0]["ssim"]
            hit = next((r for r in vt if r["ssim"] >= want), vt[-1])
            picks.append(int(hit["setting"][1:]))
            print(f"{codec} strength {s:>3} {clip:6}: CPU ssim {want:.4f} {cpu[0]['bytes']:>8} B -> VT {hit['setting']} ssim {hit['ssim']:.4f} {hit['bytes']:>8} B")
        if picks:
            print(f"{codec} strength {s:>3}: suggested q:v {max(picks)}")
PY
rm -rf "$work"
