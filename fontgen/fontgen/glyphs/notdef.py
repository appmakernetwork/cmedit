from . import glyph
from ..geom import polygon


@glyph('.notdef')
def notdef(g):
    g.contours.append(polygon([(80, 0), (80, 700), (520, 700), (520, 0)], True))
    g.contours.append(polygon([(140, 60), (140, 640), (460, 640), (460, 60)], False))
