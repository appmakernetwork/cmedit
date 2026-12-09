from . import glyph


@glyph('space', 0x20, 0xA0)   # and no-break space (CP437 0xFF)
def space(g):
    pass
