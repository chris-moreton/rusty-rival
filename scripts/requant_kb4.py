#!/usr/bin/env python3
"""Re-export a folded float king-bucket net (layout kb4hm-v1) at a chosen output scale QB (NET-2213).

Usage: requant_kb4.py <folded-float.bin> <its sha256> <width> <QB> <new out file>

Output format (little-endian i16, the engine's quantised.bin layout): l0w[3072][H] at 255, l0b[H] at 255,
l1w[8][2H] at QB, l1b[8] at 255*QB, then bullet's padding to a 64-byte boundary. Input: bullet's folded float
export, output weights already bucket-major.

Rounding: each f32 weight is widened to f64, multiplied by the scale in f64 and rounded half away from zero,
as bullet c1a3433 does (weights.rs). Version 1 of this tool, used for the audit records of 2 January 2027,
multiplied in f32 and its docstring said bullet does too; that was wrong about bullet. On kb4-512-600 no value
rounds differently either way, and this version reproduces both files byte for byte:
QB 64 gives bullet's own quantised.bin (2c5c13c9...), QB 256 gives the embedded net (2ba3514a...).

Refuses: wrong hash or size, a non-finite weight, any value outside i16, an existing output file.
"""
import sys, math, struct, hashlib
from array import array
from pathlib import Path

def f32(x): return struct.unpack('<f', struct.pack('<f', x))[0]
def round_away(x): return math.floor(x + 0.5) if x >= 0 else math.ceil(x - 0.5)

def main(a):
    src, want, h, qb, out = a[1], a[2], int(a[3]), int(a[4]), Path(a[5])
    if qb not in (64, 128, 256, 512, 1024): raise SystemExit('QB must be 64, 128, 256, 512 or 1024')
    if out.exists(): raise SystemExit('output exists')
    data = Path(src).read_bytes()
    if hashlib.sha256(data).hexdigest() != want: raise SystemExit('input hash mismatch')
    n = 3089 * h + 8
    if len(data) != 4 * n: raise SystemExit('input size mismatch')
    v = array('f'); v.frombytes(data)
    if sys.byteorder != 'little': v.byteswap()
    if not all(math.isfinite(x) for x in v): raise SystemExit('non-finite weight')
    at = 3072 * h
    parts = [(v[:at], 255), (v[at:at + h], 255), (v[at + h:at + h + 16 * h], qb), (v[at + h + 16 * h:], 255 * qb)]
    q = array('h'); diff32 = 0
    for values, scale in parts:
        for x in values:
            r = round_away(float(x) * scale)               # f64 product of the f32 weight, as bullet
            if r != round_away(f32(float(x) * scale)): diff32 += 1
            if not -32768 <= r <= 32767: raise SystemExit('value outside i16 at scale %d' % scale)
            q.append(r)
    if sys.byteorder != 'little': q.byteswap()
    b = q.tobytes(); b += bytes(b'bullet'[i % 6] for i in range((-len(b)) % 64))
    with out.open('xb') as f: f.write(b)
    o = parts[2][0]
    print('wrote %s %d bytes sha256 %s' % (out, len(b), hashlib.sha256(b).hexdigest()))
    print('QB %d: max |output weight q| %d, output bias q %s, values where f32 and f64 products round differently: %d'
          % (qb, max(abs(round_away(float(x) * qb)) for x in o), [round_away(float(x) * 255 * qb) for x in parts[3][0]], diff32))

if __name__ == '__main__': main(sys.argv)
