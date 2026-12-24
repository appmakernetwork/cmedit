"""CMeDit Fine: metrics, pens and shared construction constants
(docs/fine-brief.md). Importing this registers the variant's metrics and
pens with the glyph registry; the drawings are glyphs/fine_*.py.

Fine draws in the same frame as the other fonts (y up, baseline 0, glyphs
centred on x = 300 so the accent generator's marks land on them); the
spacing pass moves every glyph to its own side bearings afterwards."""

from .params import M as _MONO, PEN as _PEN, IS_BOLD

FM = dict(_MONO)
FM.update(
    ascent=980, descent=-250,             # room for a mark over an ascender (968)
    cap=710, xheight=550, ascender=800,   # a pixel over the caps from 10 px (r1)
    descender=-230,                       # 3 px at 11-12 px (215 gave 2)
    weight=700 if IS_BOLD else 400,
    stem=142 if IS_BOLD else 92,
    hair=108 if IS_BOLD else 78,
    overshoot=11, cap_overshoot=12,
    underline_pos=-110,
    mark_zones=(648, 780, 796, 900, 878, 968, 664),   # accents over x-height, caps, ascenders; t's top
)

# straight sides as loose as DejaVu's and Noto's (85-90), rounds 55; l's tail
# reads as open but needs a stem's clearance
SPACING = dict(sb=(78, 52, 26) if IS_BOLD else (84, 56, 28),
               space=310 if IS_BOLD else 300,
               margin=28,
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
if IS_BOLD:
    FPEN.update(
        default=(142, 108),
        bowl=(140, 98),         # bowls thin at top/bottom so e/a/B/8 eyes stay open
        diag=(128, 100),        # diagonals read heavier than stems
        dense=(120, 90),        # m's arches, crowded joins
        micro=(80, 64),         # @ (c) (r)
        slab=(136, 94),         # I's serifs, 1's base
        hair=(96, 78),
        brace=(118, 90),
    )
else:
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
SW = FPEN['default'][0] / 2          # half a stem (46 Regular, 71 Bold)
HW = FPEN['default'][1] / 2          # half a horizontal (39 Regular, 54 Bold)
OS = FM['overshoot']                 # 11
COS = FM['cap_overshoot']            # 12
XH, CAP, ASC, DSC = FM['xheight'], FM['cap'], FM['ascender'], FM['descender']
# In Bold, widen the letter body slightly (34..566 vs 56..544) so bold
# counters keep generous breathing room (classic bold optical expansion).
LO, RO = (34, 566) if IS_BOLD else (56, 544)
LS, RS = LO + SW, RO - SW            # n's stem centres
XT = XH + OS - HW                    # centre line of a lowercase round top
XB = -OS + HW                        # ... and bottom
CT = CAP + COS - HW                  # round cap top
CB = -COS + HW                       # round cap bottom
FT = CAP - HW                        # flat cap top bar
FB = HW                              # flat baseline bar
MIDY = (XT + XB) / 2                 # centre of a lowercase bowl
DOT_R = 72 if IS_BOLD else 60        # i j and punctuation dots
DOT_Y = 716 if IS_BOLD else 712      # i j dot centre
PUNCT_R = 82 if IS_BOLD else 70      # . : ; ! ? … dots


def _register():
    from . import glyphs as G
    G.VARIANT_METRICS['fine'] = FM
    G.VARIANT_PENS['fine'] = FPEN


_register()
