#!/bin/sh
# Regenerates assets/cinder-256.png (the window icon and sidebar logo) and assets/cinder.ico (the .exe and installer)
# from assets/cinder.svg. Needs rsvg-convert (librsvg) and python3. Without a local rsvg-convert, set RENDER_HOST to
# an ssh host that has one; the SVG is rendered in a temp folder there, which is removed afterwards.
# Run from the repo root:  tools/icons.sh   or   RENDER_HOST=mypc tools/icons.sh
set -eu
sizes="16 24 32 48 64 256"
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
if [ -n "${RENDER_HOST:-}" ]; then
    dir=$(ssh "$RENDER_HOST" mktemp -d)
    scp -q assets/cinder.svg "$RENDER_HOST:$dir/"
    ssh "$RENDER_HOST" "cd '$dir' && for s in $sizes; do rsvg-convert -w \$s -h \$s cinder.svg -o \$s.png; done"
    scp -q "$RENDER_HOST:$dir/*.png" "$out/"
    ssh "$RENDER_HOST" rm -rf "$dir"
else
    for s in $sizes; do rsvg-convert -w "$s" -h "$s" assets/cinder.svg -o "$out/$s.png"; done
fi
cp "$out/256.png" assets/cinder-256.png
# an .ico of PNG entries (Windows Vista and later read these at every size)
python3 -I - "$out" assets/cinder.ico $sizes <<'EOF'
import struct, sys
out, ico, sizes = sys.argv[1], sys.argv[2], [int(s) for s in sys.argv[3:]]
pngs = [open(f"{out}/{s}.png", "rb").read() for s in sizes]
head, off = struct.pack("<HHH", 0, 1, len(pngs)), 6 + 16 * len(pngs)
for s, png in zip(sizes, pngs):
    head += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(png), off)
    off += len(png)
open(ico, "wb").write(head + b"".join(pngs))
EOF
