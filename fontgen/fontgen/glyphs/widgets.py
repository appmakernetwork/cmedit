"""Editor controls and status symbols shared by Mono, Sans and Fine."""

from . import glyph
from ..geom import ellipse_path, line, polygon
from ..params import BOX_MID as MID, IS_BOLD, SPINNER

RULE = 86 if IS_BOLD else 66


def shape(g, *points):
    g.contours.append(polygon(points))


def hole(g, *points):
    g.contours.append(polygon(points, clockwise=False))


@glyph('uni21C5', 0x21C5)
def up_down(g):
    for x, sign in ((165, 1), (435, -1)):
        y = MID + sign * 344
        shape(g, (x-140, y-sign*180), (x, y), (x+140, y-sign*180))
        g.rect(x-RULE/2, MID-322 if sign > 0 else y+160,
               x+RULE/2, y-160 if sign > 0 else MID+322)


@glyph('uni2215', 0x2215)
def division_slash(g):
    g.chain(line((54, -112), (546, 692)), pen=(RULE+10, RULE), caps=('h', 'h'))


def grid(g, count):
    # Carve equal counters out of one square so all grid lines share edges.
    g.rect(40, MID-260, 560, MID+260)
    weight = RULE if count < 3 else RULE-18
    step = (520-weight)/count
    for i in range(count):
        for j in range(count):
            x = 40+i*step
            y = MID-260+j*step
            hole(g, (x+weight,y+weight), (x+step,y+weight),
                 (x+step,y+step), (x+weight,y+step))


@glyph('uni229E', 0x229E)
def squared_plus(g):
    grid(g, 2)


@glyph('uni25A1', 0x25A1)
def open_square(g):
    grid(g, 1)


@glyph('uni25A6', 0x25A6)
def table(g):
    grid(g, 3)


@glyph('uni2315', 0x2315)
def search(g):
    g.stroke(ellipse_path(354, 413, 174, 174), stem=RULE+10, hair=RULE)
    g.chain(line((225, 282), (43, 49)), pen=(RULE+26, RULE+14))


@glyph('uni25AA', 0x25AA)
def small_square(g):
    g.rect(155, MID-145, 445, MID+145)


@glyph('uni25B0', 0x25B0)
def folder(g):
    shape(g, (24, 108), (146, 442), (576, 442), (454, 108))


@glyph('uni25B4', 0x25B4)
def up(g):
    shape(g, (101, MID-136), (300, MID+171), (499, MID-136))


@glyph('uni25B8', 0x25B8)
def right(g):
    shape(g, (164, MID-199), (471, MID), (164, MID+199))


@glyph('uni25BE', 0x25BE)
def down(g):
    shape(g, (101, MID+136), (300, MID-171), (499, MID+136))


@glyph('uni25C6', 0x25C6)
def diamond(g):
    shape(g, (21, MID), (300, MID+303), (579, MID), (300, MID-303))


@glyph('uni25E9', 0x25E9)
def upper_left_square(g):
    g.rect(40, MID-260, 560, MID+260)
    hole(g, (40+RULE, MID-260+RULE), (560-RULE, MID-260+RULE),
         (560-RULE, MID+260-RULE))


@glyph('uni2630', 0x2630)
def details(g):
    for y in (MID-202, MID, MID+202):
        g.rect(45, y-RULE/2, 555, y+RULE/2)


@glyph('uni26A0', 0x26A0)
def warning(g):
    shape(g, (5, -36), (300, 657), (595, -36))
    inset = 96 if IS_BOLD else 78
    hole(g, (5+inset, 22), (595-inset, 22), (300, 657-2*inset))
    shape(g, (265, 322), (335, 322), (325, 156), (275, 156))
    g.fill(ellipse_path(300, 93, 35, 35))


@glyph('uni26A1', 0x26A1, cells=2)
def lightning(g):
    shape(g, (589, 724), (918, 724), (663, 375), (924, 375),
          (350, -164), (511, 218), (276, 218))


@glyph('uni2715', 0x2715)
def close(g):
    for a, b in ((75, 525), (525, 75)):
        g.chain(line((a, MID-225), (b, MID+225)), pen=(RULE+16, RULE+16))


@glyph('uni2726', 0x2726)
def sparkle(g):
    shape(g, (300, 625), (375, 358), (590, MID), (375, 192),
          (300, -75), (225, 192), (10, MID), (225, 358))


@glyph('uni274F', 0x274F)
def drop_shadow_square(g):
    shape(g, (31, 537), (465, 537), (569, 433), (569, 7), (135, 7), (31, 111))
    hole(g, (31+RULE, 111+RULE), (465-RULE, 111+RULE),
         (465-RULE, 537-RULE), (31+RULE, 537-RULE))


# Unicode braille dots 1–3 form the left column, 4–6 the right. Keep
# their positions fixed between animation frames, even on sparse frames.
def register_pattern(cp):
    @glyph('uni%04X' % cp, cp)
    def dots(g):
        radius = 86 if IS_BOLD else 73
        for i in range(6):
            if cp & (1 << i):
                g.fill(ellipse_path(174+252*(i//3), MID+242*(1-i%3), radius, radius))


for char in SPINNER:
    register_pattern(ord(char))
