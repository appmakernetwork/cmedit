"""Global metrics and style parameters. Every glyph reads these; change a
number here and the whole font follows."""

M = dict(
    upm=1000,
    advance=600,          # every glyph: a 9x16-ish VGA cell
    ascent=800,           # hhea/typo/win: the cell box
    descent=-250,
    cap=700,
    xheight=520,
    ascender=740,         # b d h k l
    descender=-210,
    weight=400,
    stem=112,             # vertical stem: VGA's 2-pixel verticals (~133 u in a 9-px cell)...
    hair=64,              # ...over 1-pixel horizontals (~66 u in a 16-px cell)
    underline_pos=-120,
    overshoot=10,         # round bowls pass the line by this much
    copyright='Copyright (c) 2026 Benjamin Marsh. Licensed under the SIL Open Font License 1.1.',
)

# bowl squareness: superellipse exponents (2 = circle), design brief section 2
# Weight: owner chose option B (2026-12-10): stem 112 / hair 64, letters 64..536.
SQ_LOWER = 3.6     # round 2 (owner: "more DOS"): flat-sided, tight corners
SQ_CAPS = 3.8
SQ_DIGIT = 3.8      # 4.0 pinched the 0's inner corners (review r2)
SQ_DOT = 4.5

# pens: (vertical stem width, horizontal stroke thickness), design brief section 2
PEN = dict(
    default=(112, 64),
    bowl=(112, 58),
    dense=(92, 56),      # m w M W # % &   (review r2: 100/60 plugged m)
    micro=(66, 46),      # @ (c) (r)       (review r2: 84/52 closed @'s moats)
    slab=(112, 58),      # serifs: only on narrow letters (i l 1 I j)
    hair=(68, 50),       # the 0 slash, light accents (review r2)
    brace=(94, 58),
    box_light=(74, 74),      # review r2: harmonise with the 64 u text horizontals
    box_heavy=(140, 140),
    box_double=(60, 60),     # two rails, centres +-70 from the midline: an 80 u gap
)
BOX_MID = 275          # (ascent + descent) / 2

FAMILY = 'CMeDit Mono'     # working name
