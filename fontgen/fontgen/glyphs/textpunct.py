"""Typographic punctuation for running text (Claude): curly quotes, low
quotes, dashes and the ellipsis. Not on a DOS screen, but the Sans is for
reading and editors meet these in prose and Markdown."""

from . import glyph
from ..geom import line
from .ascii import _comma_at, OP_MID

QY = 610            # centre of a quote's head: level with the cap/ascender top


def _quote(g, cx, cy, turned=False):
    before = len(g.contours)
    _comma_at(g, cx, cy, r=52.0)
    if turned:                               # ‘ “ : the comma turned round
        g.rotate(180, cx, cy - 60, since=before)


@glyph('quoteleft', 0x2018)
def quoteleft(g):
    _quote(g, 300, QY - 120, turned=True)


@glyph('quoteright', 0x2019)
def quoteright(g):
    _quote(g, 300, QY)


@glyph('quotesinglbase', 0x201A)
def quotesinglbase(g):
    _quote(g, 300, 60)


@glyph('quotedblleft', 0x201C)
def quotedblleft(g):
    for cx in (210, 400):
        _quote(g, cx, QY - 120, turned=True)


@glyph('quotedblright', 0x201D)
def quotedblright(g):
    for cx in (200, 390):
        _quote(g, cx, QY)


@glyph('quotedblbase', 0x201E)
def quotedblbase(g):
    for cx in (200, 390):
        _quote(g, cx, 60)


@glyph('endash', 0x2013)
def endash(g):
    g.chain(line((40, OP_MID), (560, OP_MID)))


@glyph('emdash', 0x2014, 0x2015)      # and ― horizontal bar (every font)
def emdash(g):
    # a full cell, as a terminal draws it; the Sans keeps the cell too
    g.chain(line((0, OP_MID), (600, OP_MID)), caps=('butt', 'butt'))


@glyph('ellipsis', 0x2026)
def ellipsis(g):
    from ..geom import ellipse_path
    from ..params import SQ_DOT
    for cx in (100, 300, 500):
        g.fill(ellipse_path(cx, 50, 46, 46, SQ_DOT))
