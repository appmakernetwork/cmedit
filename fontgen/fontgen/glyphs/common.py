"""Shared construction constants, derived from params so a retune carries
through every glyph module. Not a glyph module itself (no @glyph here)."""

from ..params import M, PEN, IS_BOLD

SW = PEN['default'][0] / 2          # half a stem (56 Regular, 78 Bold)
HW = PEN['default'][1] / 2          # half a horizontal (32 Regular, 44 Bold)
# In Bold, expand the outer letter zone slightly (48..552 vs 64..536) so bold
# stems grow outward instead of crushing inner counters inside the 600 u cell.
LO, RO = (48, 552) if IS_BOLD else (64, 536)
LS, RS = LO + SW, RO - SW           # their stem centre lines
OS = M['overshoot']                 # lowercase overshoot (10)
COS = 12                            # caps and digits overshoot
XH, CAP, ASC, DSC = M['xheight'], M['cap'], M['ascender'], M['descender']
XT = XH + OS - HW                   # centre line of a lowercase round top
XB = -OS + HW                       # ... and of a lowercase round bottom
CT = CAP + COS - HW                 # centre line of a round cap top
CB = -COS + HW                      # ... and bottom
FT = CAP - HW                       # centre line of a flat cap top bar (E F T ...)
FB = HW                             # ... and a flat baseline bar (E L Z ...)

# --------------------------------------------------------------------------
# shared skeletons (round 3: Neon's review fixes, so whole families follow)

from ..geom import line, cubic, sarc          # noqa: E402
from ..params import SQ_LOWER as _NL          # noqa: E402

MIDY = (XT + XB) / 2                          # centre of a lowercase bowl


def right_bowl():
    """g's bowl (also d q, mirrored for b p): round on the left, meeting a
    stem at RS, thinned where it joins. Joins at XT-68 / XB+68 with flatter
    handles so the bowl does not sag into a notch beside the stem."""
    return [cubic((300, XT), (400, XT), (452, XT - 14), (RS, XT - 68)).w(1.0, 0.72, 0.55, 1.0).rev(),
            sarc(300, MIDY, 300 - LS, XT - MIDY, _NL, 90, 270),
            cubic((300, XB), (400, XB), (452, XB + 14), (RS, XB + 68)).w(1.0, 0.72, 0.55, 1.0)]


def n_arch():
    """n's arch and right leg (also h, r, and u turned round). The rise is
    pulled into the corner so the roof stays level with the squared shoulder."""
    return [cubic((LS, 420), (LS + 22, 492), (215, XT), (300, XT)).w(0.72, 1.0, 0.0, 0.45),
            sarc(300, 360, RS - 300, XT - 360, _NL, 90, 0),
            line((RS, 360), (RS, 0))]


def scaled(stem, hair):
    """A pen chosen against the round-2 default (120, 68), kept in the same
    proportion to the current default so a weight change carries through."""
    from ..params import PEN as _PEN
    ds, dh = _PEN['default']
    return (stem * ds / 120.0, hair * dh / 68.0)
