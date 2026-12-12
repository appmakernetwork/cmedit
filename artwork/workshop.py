"""Render and embed CMeDit's Workshop palette. Optional, outside the build.

From the repository root, with Blender 4.3 and DejaVu Sans Bold installed,
run blender --factory-startup -b -P artwork/workshop.py
The order of the 48px tiles matches renderTools in Cmedit.ChromeGfx.
"""

import base64
import tempfile
import textwrap
from pathlib import Path
import bpy as b
from mathutils import Vector
from math import sin, cos, pi

b.ops.wm.read_factory_settings(use_empty=True)
sc = b.context.scene
sc.render.engine = "CYCLES"
sc.cycles.samples = 64
sc.cycles.use_denoising = False
sc.cycles.max_bounces = 3
sc.render.film_transparent = True
sc.render.resolution_x = 288
sc.render.resolution_y = 144
sc.render.resolution_percentage = 100
sc.render.image_settings.file_format = "PNG"
sc.render.image_settings.color_mode = "RGBA"
sc.view_settings.view_transform = "Standard"
sc.world = b.data.worlds.new("Studio")
sc.world.use_nodes = True
sc.world.node_tree.nodes["Background"].inputs[0].default_value = (0.21, 0.24, 0.3, 1)
b.ops.object.camera_add(location=(0, 0, 16))
cam = sc.camera = b.context.object
cam.data.type = "ORTHO"
cam.data.ortho_scale = 12
for pos, power, size in [
    ((-5, 6, 10), 1080, 6),
    ((6, 2, 8), 370, 6),
    ((2, -6, 3), 260, 3),
]:
    b.ops.object.light_add(type="AREA", location=pos)
    o = b.context.object
    o.data.energy = power
    o.data.shape = "DISK"
    o.data.size = size
    o.rotation_euler = (
        (Vector((0, 0, 0)) - o.location).to_track_quat("-Z", "Y").to_euler()
    )
font = b.data.fonts.load("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf")
mats = {}


def mat(hex):
    key = hex
    if key in mats:
        return mats[key]
    ma = b.data.materials.new(hex)
    ma.use_nodes = True
    col = tuple(((int(hex[i : i + 2], 16) / 255) ** 2.2 for i in [0, 2, 4])) + (1,)
    tree = ma.node_tree
    bs = tree.nodes["Principled BSDF"]
    bs.inputs["Base Color"].default_value = col
    bs.inputs["Metallic"].default_value = 0.64 if hex in (white, gold) else 0.02
    bs.inputs["Roughness"].default_value = 0.3
    mats[key] = ma
    return ma


def finish(o, c, z, bevel=0):
    o.location += Vector((X, Y, z))
    o.data.materials.append(mat(c))
    if bevel > 0:
        mod = o.modifiers.new("Soft edges", "BEVEL")
        mod.width = bevel
        mod.segments = 5
        o.modifiers.new("Normals", "WEIGHTED_NORMAL")


def poly(pts, c, z=0, d=0.16, bevel=None):
    n = len(pts)
    if sum((x * y1 - y * x1 for (x, y), (x1, y1) in zip(pts, pts[1:] + pts[:1]))) < 0:
        pts = pts[::-1]
    mesh = b.data.meshes.new("Profile")
    mesh.from_pydata(
        [(x, y, h) for h in (-d, 0) for x, y in pts],
        [],
        [tuple(reversed(range(n))), tuple(range(n, 2 * n))]
        + [(i, (i + 1) % n, (i + 1) % n + n, i + n) for i in range(n)],
    )
    o = b.data.objects.new("Profile", mesh)
    sc.collection.objects.link(o)
    finish(o, c, z, bevel if bevel is not None else 0.035)


def dot(x, y, r, c, z=0):
    b.ops.mesh.primitive_cylinder_add(
        vertices=48, radius=r, depth=0.16, location=(x, y, 0)
    )
    finish(b.context.object, c, z - 0.08, min(0.035, r * 0.62))


def stroke(pts, c, r=0.09, z=0, loop=False):
    cu = b.data.curves.new("Stroke", "CURVE")
    cu.dimensions = "3D"
    cu.bevel_depth = r
    cu.bevel_resolution = 5
    sp = cu.splines.new("POLY")
    sp.points.add(len(pts) - 1)
    for p, (x, y) in zip(sp.points, pts):
        p.co = (x, y, 0, 1)
    sp.use_cyclic_u = loop
    o = b.data.objects.new("Stroke", cu)
    sc.collection.objects.link(o)
    finish(o, c, z)
    if not loop:
        for x, y in [pts[0], pts[-1]]:
            b.ops.mesh.primitive_uv_sphere_add(
                segments=20, ring_count=12, radius=r, location=(x, y, 0)
            )
            finish(b.context.object, c, z)


def oval(rx, ry, c, r=0.09, z=0):
    stroke(
        [(rx * cos(i * pi / 32), ry * sin(i * pi / 32)) for i in range(64)],
        c,
        r,
        z,
        True,
    )


def box(x, y, w, h, c, z=0, angle=0, bevel=None):
    pts = [
        (
            x + a * w * cos(angle) - v * h * sin(angle),
            y + a * w * sin(angle) + v * h * cos(angle),
        )
        for a, v in [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)]
    ]
    poly(pts, c, z, bevel=bevel)


def label(t, h, c, z):
    cu = b.data.curves.new("Type", "FONT")
    cu.font = font
    cu.body = t
    cu.align_x = "CENTER"
    cu.align_y = "CENTER"
    cu.extrude = 0.04
    cu.bevel_depth = 0.012
    cu.bevel_resolution = 3
    o = b.data.objects.new(t, cu)
    sc.collection.objects.link(o)
    b.context.view_layer.update()
    k = h / o.dimensions.y
    o.scale = (k, k, k)
    o.location.y = -k * sum((v[1] for v in o.bound_box)) / 8
    finish(o, c, z)


def tile(n):
    global X, Y
    X = (n % 6 - 2.5) * 2
    Y = 2 - 2 * (n // 6)


def diag(a, v):
    return ((a - v) * 0.7071, (a + v) * 0.7071)


def bar(a, length, w, c, z=0):
    box(*diag(a, 0), length, w, c, z, pi / 4)


def draw():
    tile(0)
    poly(
        [diag(a, v) for a, v in [(-1.08, 0), (-0.38, -0.24), (-0.38, 0.24)]],
        "FFDBAB",
        -0.02,
        bevel=0.025,
    )
    bar(0.07, 1.1, 0.46, gold)
    bar(0.58, 0.19, 0.47, white, 0.035)
    bar(0.8, 0.31, 0.45, red)
    poly(
        [diag(a, v) for a, v in [(-1.08, 0), (-0.82, -0.1), (-0.82, 0.1)]],
        dark,
        0.04,
        bevel=0.01,
    )
    stroke([diag(-0.4, 0.08), diag(0.46, 0.08)], "A15B27", 0.033, 0.01)
    tile(1)
    bar(-0.7, 0.41, 0.36, green)
    bar(0.14, 1.39, 0.67, white)
    bar(-0.42, 0.18, 0.68, dark, 0.05)
    bar(0.63, 0.28, 0.69, green, 0.05)
    stroke([(-0.64, -0.81), (0.44, -0.81)], green, 0.085)
    tile(2)
    stroke([(-0.59, -0.59), (0.59, 0.59)], blue, 0.11)
    for a in [-0.59, 0.59]:
        dot(a, a, 0.205, white, 0.16)
    tile(3)
    poly(
        [
            diag(a, v)
            for a, v in [
                (-0.91, -0.18),
                (0.05, -0.18),
                (0.05, -0.57),
                (0.99, 0),
                (0.05, 0.57),
                (0.05, 0.18),
                (-0.91, 0.18),
            ]
        ],
        red,
        d=0.23,
    )
    tile(4)
    c = white
    stroke([(-0.67, -0.5), (0.67, -0.5), (0.67, 0.5), (-0.67, 0.5)], c, 0.1, loop=True)
    for x in [-0.67, 0.67]:
        for y in [-0.5, 0.5]:
            box(x, y, 0.26, 0.26, gold, 0.15)
    tile(5)
    oval(0.71, 0.53, white, 0.107)
    tile(6)
    label("T", 1.35, white, 0.04)
    tile(7)
    dot(0, 0, 0.77, red)
    label("1", 0.85, white, 0.11)
    tile(8)
    box(0, 0.02, 0.34, 0.71, purple)
    dot(0, 0.42, 0.39, purple, 0.06)
    box(0, -0.37, 1.48, 0.43, white, 0.02)
    box(0, -0.16, 0.82, 0.2, gold, 0.08)
    box(0, -0.71, 1.39, 0.14, purple)
    tile(9)
    stroke([(-0.44, -0.44), (0.44, 0.44)], "D69653", 0.355)
    bar(0, 0.63, 0.61, white, 0.39)
    for a in [-0.55, 0.55]:
        for v in [-0.116, 0.116]:
            dot(*diag(a, v), 0.058, dark, 0.37)
    tile(10)
    poly([(-0.79, 0.01), (-0.09, 0.71), (0.63, -0.01), (-0.09, -0.74)], white)
    poly([(-0.69, -0.02), (0.53, -0.02), (-0.08, -0.63)], blue, 0.056, bevel=0.025)
    stroke([(-0.48, 0.73), (-0.08, 0.33)], white, 0.09, 0.08)
    dot(0.64, -0.51, 0.169, blue, 0.05)
    tile(11)
    stroke([(-0.46, 0.77), (-0.46, -0.46), (0.77, -0.46)], white, 0.123, 0.16)
    stroke([(-0.77, 0.46), (0.46, 0.46), (0.46, -0.77)], green, 0.123, -0.12)
    for i, t in enumerate([1, -1]):
        tile(12 + i)
        c = green if i else gold
        pts = (
            [(-0.39, 0.37), (0.16, 0.37)]
            + [
                (0.16 + 0.48 * cos(a * pi / 40), -0.11 + 0.48 * sin(a * pi / 40))
                for a in range(20, -21, -1)
            ]
            + [(-0.27, -0.59)]
        )
        stroke([(x * t, y) for x, y in pts], c, 0.125)
        poly(
            [(x * t, y) for x, y in [(-0.86, 0.36), (-0.19, 0.85), (-0.19, -0.13)]],
            c,
            0.14,
            bevel=0.038,
        )


white, gold, red, green, blue, purple, dark = (
    "E7F0FF",
    "FFAC38",
    "FF652E",
    "40DBCB",
    "71C8FF",
    "AE5837",
    "202030",
)
draw()
tile(14)
# Trace one continuous outline to avoid coincident faces at the centre.
arrows = []
for i in range(4):
    a = i * pi / 2
    arrows.extend(
        (cos(a) * x - sin(a) * y, sin(a) * x + cos(a) * y)
        for x, y in [
            (0.13, -0.13),
            (0.42, -0.13),
            (0.42, -0.37),
            (0.9, 0),
            (0.42, 0.37),
            (0.42, 0.13),
        ]
    )
poly(arrows, white)
tile(15)
bar(-0.34, 0.87, 0.87, white)
bar(0.395, 0.73, 0.87, "FA6083")
bar(0.01, 0.11, 0.89, "C2386D", 0.03)
tile(16)
poly(
    [(0.69 * cos(i * pi / 24), 0.6 * sin(i * pi / 24) - 0.22) for i in range(19, 54)]
    + [(0, 0.91)],
    blue,
)
stroke([(-0.37, -0.3), (-0.23, -0.51), (-0.09, -0.56)], white, 0.079, 0.06)
tile(17)
for i in range(9):
    box(
        (i % 3 - 1) * 0.54,
        (i // 3 - 1) * 0.54,
        0.505,
        0.505,
        [blue, white, "3576C8", white, "3576C8", blue, "3576C8", blue, white][i],
    )
with tempfile.TemporaryDirectory() as temp:
    path = Path(temp) / "workshop.png"
    sc.render.filepath = str(path)
    b.ops.render.render(write_still=True)
    # Discard Blender's timestamps and render statistics.
    raw = path.read_bytes()
    png = bytearray(raw[:8])
    i = 8
    while i < len(raw):
        end = i + 12 + int.from_bytes(raw[i : i + 4], "big")
        if raw[i + 4 : i + 8] in (b"IHDR", b"IDAT", b"IEND"):
            png.extend(raw[i:end])
        i = end
    data = base64.b64encode(png).decode("ascii")
header = '''-- Generated by artwork/workshop.py, 18 transparent 48px tiles.
module Cmedit.Workshop (workshopAtlas) where

import Cmedit.Image (Image(..), decodeImage)
import Cmedit.VtImage (base64Decode)

workshopAtlas :: Maybe Image
workshopAtlas = do
  png <- base64Decode atlas
  case decodeImage png of
    Right img | imgW img == 288 && imgH img == 144 -> Just img
    _ -> Nothing
  where
    atlas = "'''
target = Path(__file__).resolve().parents[1] / "src/Cmedit/Workshop.hs"
target.write_text(header + "\\\n             \\".join(textwrap.wrap(data, 120)) + '"\n')
