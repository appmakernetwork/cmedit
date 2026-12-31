"""Compare scene transforms with independently integrated SVG cubic curves."""
import argparse
import os
import subprocess
from pathlib import Path

os.environ.update(OPENBLAS_NUM_THREADS='1', OMP_NUM_THREADS='1')
import numpy as np

CONTROLS = {
    "wave": (10,170,60,130,100,210,190,160),
    "s": (10,80,80,-90,150,230,210,46),
    "fast": (10,115,0,114,44,-80,208,94),
    "loop": (100,145,80,10,-20,55,120,60),
    "startflat": (10,90,10,90,81,45,208,120),
    "inflect": (10,110,68,-15,114,86,210,98),
    "line_accel": (10,110,10,110,10,110,210,110),
    "line_decel": (10,110,210,110,210,110,210,110),
    "cusp": (0,0,100,0,50,0,40,0),
    "loop2": (0,0,300,300,-150,-150,45,45),
    "reverse": (18,10,300,310,-40,-44,0,1),
    "coincident": (0,0,55,15,-65,80,0,0),
    "oscillate": (20,5,20,120,0,-120,0,5),
}

def cases(stress):
    if not stress:
        for key, points in CONTROLS.items():
            yield key, points, None
        return
    rng = np.random.default_rng(0xb37d)
    for tag, count in (("random", 256), ("zero", 64), ("line", 64)):
        for _ in range(count):
            p = list(rng.integers(-160, 260, size=(4, 2)).flatten())
            if tag == "zero":
                p[2:4] = p[:2]
            if tag == "line":
                p[3::2] = [p[1]] * 3
            yield tag, p, None
    # A narrow pair of roots in the derivative. Probe the tiny interval
    # between the two reversals directly, in addition to the common offsets.
    for k in range(16):
        a, b = 10+62*k, 55+62*k
        p = [0,0, a*b/1000,0, (2*a*b-(a+b)*500)/1000,0,
             (3*a*b-(a+b)*1500+1000000)/1000,0]
        yield "double", p, (a+b)/2000

def probes(stress):
    steps = 32768 if stress else 131072
    t = np.linspace(0, 1, steps+1)
    u = 1-t
    basis = np.stack([u**3, 3*u*u*t, 3*u*t*t, t**3], axis=1)
    for name, points, root in cases(stress):
        p, a, b, q = controls = np.asarray(points, dtype=np.float64).reshape(4,2)
        vals = basis @ controls
        dist = np.r_[0, np.cumsum(np.linalg.norm(np.diff(vals, axis=0), axis=1))]
        percentages = [.01, .1, *range(1,100), 99.9, 99.99]
        if stress:
            percentages = [.001,.01,.1,.5,1,2,4,7,11,17,23,29,33,37,43,49,50,53,
                           59,61,67,71,77,83,91,95,97,99,99.9,99.99,99.999]
        if root is not None:
            pct = np.interp(root, t, dist) / dist[-1] * 100
            percentages.extend([pct-.0001, pct, pct+.0001])
        d = "M%g %gC%g %g %g %g %g %g" % tuple(points)
        for pct in percentages:
            r = np.interp(dist[-1]*pct/100, dist, t)
            v = 1-r
            pos = p*v**3 + 3*a*v*v*r + 3*b*v*r*r + q*r**3
            tangent = (a-p)*v*v + 2*(b-a)*r*v + (q-b)*r*r
            if np.linalg.norm(tangent) < 1e-7:
                raise ValueError(f"Probe placed at a singularity on {d}")
            tangent /= np.linalg.norm(tangent)
            job = (f'<svg width="240" height="200"><defs><path id="p" d="{d}"/></defs>'
                   '<text text-anchor="middle" font-size="12" font-family="monospace">'
                   f'<textPath href="#p" startOffset="{pct}%">H</textPath></text></svg>')
            yield name, job, [*pos, *tangent]

def measure(binary, tags, jobs, expected):
    output = subprocess.check_output([binary.resolve()], input="\n".join(jobs)+"\n",
                                     timeout=60, text=True).splitlines()
    assert len(output) == len(jobs)
    actual = np.array([[float(x) for x in row.split()] for row in output])
    assert actual.shape == expected.shape and np.isfinite(actual).all()
    directions = actual[:,2:]
    directions /= np.linalg.norm(directions, axis=1)[:,None]
    dot = np.sum(directions * expected[:,2:], axis=1)
    angles = np.degrees(np.arccos(np.clip(dot,-1,1)))
    distances = np.linalg.norm(actual[:,:2]-expected[:,:2], axis=1)
    assert np.isfinite(angles).all() and np.isfinite(distances).all()
    for key in ["all", *dict.fromkeys(tags)]:
        mask = np.ones(len(tags), dtype=bool) if key == "all" else np.array(tags) == key
        stats = [n for v in (distances, angles) for n in np.percentile(v[mask], [50,95,100])]
        print(binary.name, key, mask.sum(), *[f"{n:.6f}" for n in stats], sep="\t")

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", nargs="+", type=Path, help="track_positions executable")
    parser.add_argument("--stress", action="store_true", help="400 extra synthetic curves")
    args = parser.parse_args()
    tags, jobs, reference = zip(*probes(args.stress))
    print("build\tset\tprobes\tpoint_p50\tpoint_p95\tpoint_max\tdeg_p50\tdeg_p95\tdeg_max")
    for binary in args.binary:
        measure(binary, tags, jobs, np.asarray(reference))
