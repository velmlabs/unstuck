#!/usr/bin/env python3
"""tape.py <file>: is each white flash of a recording heard at the same moment? Used by the test in src/wintape.rs."""
import array, subprocess, sys
f = sys.argv[1]; ff = lambda *a: subprocess.run(["ffmpeg", "-v", "error", "-i", f, *a, "-"], capture_output=True, check=True).stdout
b = ff("-vf", "fps=50:start_time=0,scale=1:1", "-f", "rawvideo", "-pix_fmt", "gray"); s = array.array("h", ff("-af", "aresample=8000:async=1:first_pts=0", "-ac", "1", "-f", "s16le"))
on = lambda l, quiet: [k for k in range(quiet, len(l)) if l[k] and not any(l[k - quiet:k])]; light = [k / 50 for k in on([v > 128 for v in b], 15)]; tone = [k / 100 for k in on([max(map(abs, s[k:k + 80]), default=0) > 1000 for k in range(0, len(s), 80)], 30)]
print("light", light, "tone", tone); off = [min((t - l for t in tone), key=abs) for l in light if light]; print("tone after light:", [round(o, 2) for o in off]); assert len(light) >= 4 and all(abs(o) < 0.15 for o in off[:4]), "picture and sound are apart"
