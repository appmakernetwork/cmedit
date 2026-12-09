"""CMeDit Fine: metrics, pens and shared construction constants
(docs/fine-brief.md). Importing this registers the variant's metrics and
pens with the glyph registry; the drawings are glyphs/fine_*.py.

Fine draws in the same frame as the other fonts (y up, baseline 0, glyphs
centred on x = 300 so the accent generator's marks land on them); the
spacing pass moves every glyph to its own side bearings afterwards."""

from .params import M as _MONO, PEN as _PEN

FM = dict(_MONO)
FM.update(
    ascent=980, descent=-250,             # room for a mark over an ascender (968)
    cap=710, xheight=550, ascender=800,   # a pixel over the caps from 10 px (r1)
    descender=-230,                       # 3 px at 11-12 px (215 gave 2)
    stem=92, hair=78,
    overshoot=11, cap_overshoot=12,
    underline_pos=-110,
    mark_zones=(648, 780, 796, 900, 878, 968, 664),   # accents over x-height, caps, ascenders; t's top
)

# straight sides as loose as DejaVu's and Noto's (85-90), rounds 55; l's tail
# reads as open but needs a stem's clearance
SPACING = dict(sb=(84, 56, 28), space=300, margin=28,
               # the white under r's arm and f's hook reads as a gap: pull in
               adjust={'r': (0, -8), 'f': (-6, -24), 'longs': (-6, -24),
                       'l': (0, 26), 'lslash': (0, 26), 'ldot': (0, 26),
                       # h's leg and u's left stem are stems (the class sees round)
                       'h': (0, 28), 'hbar': (0, 28), 'u': (28, 0), 'mu': (28, 0),
                       # bars measure as stems: give them round-ish bearings (r1)
                       'uni002D': (-38, -38), 'endash': (-36, -36), 'emdash': (-56, -56),
                       'uni003D': (-32, -32), 'uni002B': (20, 20),
                       # serifed I and the arms of E F L: open, but need more air (r1)
                       'I': (22, 22), 'E': (0, 24), 'F': (0, 12), 'L': (0, 12)})

FPEN = dict(_PEN)
FPEN.update(
    default=(92, 78),
    bowl=(92, 72),          # bowls thin a little at top and bottom
    diag=(86, 74),          # diagonals read heavier than stems
    dense=(86, 72),         # m's arches, crowded joins
    micro=(64, 52),         # @ (c) (r)
    slab=(92, 70),          # I's serifs, 1's base
    hair=(70, 60),
    brace=(84, 70),
)

SQ = 2.35          # lowercase bowls
SQC = 2.25         # capitals
SQD = 2.3          # figures
SQ_DOT = 2.6       # dots: round, a little squared so they hold a pixel

# --- shared numbers (x about a 300 axis) -----------------------------------
SW = FPEN['default'][0] / 2          # half a stem (46)
HW = FPEN['default'][1] / 2          # half a horizontal (39)
OS = FM['overshoot']                 # 11
COS = FM['cap_overshoot']            # 12
XH, CAP, ASC, DSC = FM['xheight'], FM['cap'], FM['ascender'], FM['descender']
LO, RO = 56, 544                     # n's outer edges (a 488 body: Verdana-wide)
LS, RS = LO + SW, RO - SW            # n's stem centres (102, 498)
XT = XH + OS - HW                    # centre line of a lowercase round top (522)
XB = -OS + HW                        # ... and bottom (28)
CT = CAP + COS - HW                  # round cap top (683)
CB = -COS + HW                       # round cap bottom (27)
FT = CAP - HW                        # flat cap top bar (671)
FB = HW                              # flat baseline bar (39)
MIDY = (XT + XB) / 2                 # centre of a lowercase bowl
DOT_R = 60                           # i j and punctuation dots (1.3 stems)
DOT_Y = 712                          # i j dot centre: top at 772, under the ascender
PUNCT_R = 70                         # . : ; ! ? … dots: 2 px tall from 12 px (r1)


def _register():
    from . import glyphs as G
    G.VARIANT_METRICS['fine'] = FM
    G.VARIANT_PENS['fine'] = FPEN


_register()
