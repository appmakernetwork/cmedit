"""A minimal TrueType (glyf) font writer, standard library only.

Writes cmap (4 and 12), glyf, head, hhea, hmtx, loca, maxp, name, OS/2,
post, an optional kern, and (hinted=True) cvt, prep and gasp with each
glyph's vertical hinting program from hint.py. Every simple glyph sets OVERLAP_SIMPLE because strokes overlap
(nonzero union) rather than being merged.
"""

import math
import os
import struct
import time

ON_CURVE = 0x01
X_SHORT = 0x02
Y_SHORT = 0x04
X_SAME = 0x10      # with X_SHORT: positive
Y_SAME = 0x20
OVERLAP_SIMPLE = 0x40


class TTGlyph:
    def __init__(self, name, codepoints, contours, advance):
        self.name = name
        self.codepoints = list(codepoints)
        self.contours = contours   # [[(x, y, on)]] already integer
        self.advance = advance
        self.instructions = b''

    def bbox(self):
        pts = [p for c in self.contours for p in c]
        if not pts:
            return None
        xs = [p[0] for p in pts]
        ys = [p[1] for p in pts]
        return min(xs), min(ys), max(xs), max(ys)


def round_contours(contours):
    out = []
    for c in contours:
        r = []
        for x, y, on in c:
            p = (int(round(x)), int(round(y)), bool(on))
            if r and p[:2] == r[-1][:2] and p[2] == r[-1][2]:
                continue
            r.append(p)
        while len(r) > 1 and r[0][:2] == r[-1][:2] and r[0][2] == r[-1][2]:
            r.pop()
        if len(r) >= 3:
            out.append(r)
    return out


def _glyf_entry(g):
    if not g.contours:
        return b''
    xmin, ymin, xmax, ymax = g.bbox()
    data = struct.pack('>hhhhh', len(g.contours), xmin, ymin, xmax, ymax)
    ends, n = [], 0
    for c in g.contours:
        n += len(c)
        ends.append(n - 1)
    data += struct.pack('>%dH' % len(ends), *ends)
    data += struct.pack('>H', len(g.instructions)) + g.instructions
    flags, xs, ys = bytearray(), bytearray(), bytearray()
    px = py = 0
    first = True
    for c in g.contours:
        for x, y, on in c:
            f = ON_CURVE if on else 0
            if first:
                f |= OVERLAP_SIMPLE
                first = False
            dx, dy = x - px, y - py
            px, py = x, y
            if dx == 0:
                f |= X_SAME
            elif -255 <= dx <= 255:
                f |= X_SHORT | (X_SAME if dx > 0 else 0)
                xs.append(abs(dx))
            else:
                xs += struct.pack('>h', dx)
            if dy == 0:
                f |= Y_SAME
            elif -255 <= dy <= 255:
                f |= Y_SHORT | (Y_SAME if dy > 0 else 0)
                ys.append(abs(dy))
            else:
                ys += struct.pack('>h', dy)
            flags.append(f)
    data += bytes(flags) + bytes(xs) + bytes(ys)
    if len(data) % 4:
        data += b'\0' * (4 - len(data) % 4)
    return data


def _cmap(glyphs):
    m = {}
    for gid, g in enumerate(glyphs):
        for cp in g.codepoints:
            m[cp] = gid
    codes = sorted(m)
    # format 12 groups (all planes)
    groups = []
    for cp in codes:
        if groups and cp == groups[-1][1] + 1 and m[cp] == groups[-1][2] + (cp - groups[-1][0]):
            groups[-1][1] = cp
        else:
            groups.append([cp, cp, m[cp]])
    f12 = struct.pack('>HHIII', 12, 0, 16 + 12 * len(groups), 0, len(groups))
    for s, e, g in groups:
        f12 += struct.pack('>III', s, e, g)
    # format 4 (BMP), one segment per contiguous group
    segs = [(s, min(e, 0xFFFE), g) for s, e, g in groups if s <= 0xFFFE]
    segs.append((0xFFFF, 0xFFFF, 0))
    n = len(segs)
    sr = 2 * (1 << (n.bit_length() - 1))
    es = (n.bit_length() - 1)
    body = struct.pack('>%dH' % n, *[e for _, e, _ in segs]) + b'\0\0'
    body += struct.pack('>%dH' % n, *[s for s, _, _ in segs])
    body += struct.pack('>%dH' % n, *[((g - s) & 0xFFFF) if s != 0xFFFF else 1 for s, _, g in segs])
    body += struct.pack('>%dH' % n, *([0] * n))
    head4 = struct.pack('>HHHHHHH', 4, 14 + len(body), 0, 2 * n, sr, es, 2 * n - sr)
    f4 = head4 + body
    off = 4 + 8 * 2
    out = struct.pack('>HH', 0, 2)
    out += struct.pack('>HHI', 3, 1, off)
    out += struct.pack('>HHI', 3, 10, off + len(f4))
    return out + f4 + f12, codes


def _name(names):
    recs = sorted(names.items())
    strings = b''
    records = b''
    for nid, s in recs:
        enc = s.encode('utf-16-be')
        records += struct.pack('>HHHHHH', 3, 1, 0x409, nid, len(enc), len(strings))
        strings += enc
    return struct.pack('>HHH', 0, len(recs), 6 + 12 * len(recs)) + records + strings


def _checksum(data):
    data = data + b'\0' * ((4 - len(data) % 4) % 4)
    return sum(struct.unpack('>%dI' % (len(data) // 4), data)) & 0xFFFFFFFF


def _kern(pairs):
    """Legacy kern table, one format-0 subtable: [(left gid, right gid, value)]."""
    pairs = sorted(pairs)
    n = len(pairs)
    if n > 10920:
        raise ValueError('kern: %d pairs do not fit one subtable' % n)
    es = max(n, 1).bit_length() - 1
    sr = 6 * (1 << es)
    sub = struct.pack('>HHHHHHH', 0, 14 + 6 * n, 0x0001, n, sr, es, 6 * n - sr)
    sub += b''.join(struct.pack('>HHh', a, b, v) for a, b, v in pairs)
    return struct.pack('>HH', 0, 1) + sub


def build(glyphs, m, family, style='Regular', version='0.001', fixed_pitch=True, kern=None,
          hinted=True, italic_angle=0.0):
    """glyphs: list of TTGlyph, glyph 0 must be .notdef. m: metrics dict.
    kern: [(left name, right name, value)] for a proportional font.
    italic_angle: slant in degrees clockwise from vertical (positive, stored negated in post)."""
    upm = m['upm']
    is_bold = 'Bold' in style
    is_italic = 'Italic' in style or italic_angle != 0.0
    weight = 700 if is_bold else m['weight']
    mac_style = (1 if is_bold else 0) | (2 if is_italic else 0)
    fs_sel = 0x80  # USE_TYPO_METRICS
    if is_italic:
        fs_sel |= 0x01
    if is_bold:
        fs_sel |= 0x20
    if not is_bold and not is_italic:
        fs_sel |= 0x40
    if italic_angle != 0.0:
        caret_rise = 1000
        caret_run = int(round(1000 * math.tan(math.radians(italic_angle))))
        post_italic = int(round(-italic_angle * 65536))
    else:
        caret_rise, caret_run, post_italic = 1, 0, 0

    stack_max = instr_max = 0
    extra = {}
    if hinted:
        from . import hint
        cvt, cvt_index, groups = hint.cvt_table(m)
        for g in glyphs:
            g.instructions, depth = hint.glyph_program(g.contours, cvt_index)
            stack_max = max(stack_max, depth)
            instr_max = max(instr_max, len(g.instructions))
        stack_max = max(stack_max, 8)          # the prep's own depth
        extra = {b'cvt ': struct.pack('>%dh' % len(cvt), *cvt),
                 b'prep': hint.prep_program(groups), b'gasp': hint.GASP}
    glyf, loca = b'', [0]
    for g in glyphs:
        glyf += _glyf_entry(g)
        loca.append(len(glyf))
    boxes = [g.bbox() for g in glyphs if g.bbox()]
    xmin = min(b[0] for b in boxes); ymin = min(b[1] for b in boxes)
    xmax = max(b[2] for b in boxes); ymax = max(b[3] for b in boxes)
    adv_max = max(g.advance for g in glyphs)
    lsbs = [g.bbox()[0] if g.bbox() else 0 for g in glyphs]
    rsbs = [g.advance - g.bbox()[2] for g in glyphs if g.bbox()]
    maxpts = max([sum(len(c) for c in g.contours) for g in glyphs] + [0])
    maxcont = max([len(g.contours) for g in glyphs] + [0])

    # SOURCE_DATE_EPOCH keeps rebuilds byte-identical.
    epoch = int(os.environ.get("SOURCE_DATE_EPOCH", time.time())) + 2082844800   # 1904 epoch
    head = struct.pack('>IIIIHHqqhhhhHHhhh',
                       0x00010000, int(float(version) * 65536), 0, 0x5F0F3CF5,
                       0x000B, upm, epoch, epoch, xmin, ymin, xmax, ymax,
                       mac_style, 8, 2, 1, 0)
    hhea = struct.pack('>IhhhHhhhhhhhhhhhH',
                       0x00010000, m['ascent'], m['descent'], 0, adv_max,
                       min(lsbs), min(rsbs), max(b[2] for b in boxes),
                       caret_rise, caret_run, 0,
                       0, 0, 0, 0, 0, len(glyphs))
    hmtx = b''.join(struct.pack('>Hh', g.advance, l) for g, l in zip(glyphs, lsbs))
    maxp = struct.pack('>IHHHHHHHHHHHHHH', 0x00010000, len(glyphs), maxpts, maxcont,
                       0, 0, 1, 0, 0, 0, 0, stack_max, instr_max, 0, 0)
    cmap, codes = _cmap(glyphs)
    bmp = [c for c in codes if c <= 0xFFFF]
    pan_weight = 8 if is_bold else 5
    pan_letterform = 9 if is_italic else 0
    if fixed_pitch:
        panose = bytes([2, 0, pan_weight, 9, 0, 0, 0, pan_letterform, 0, 0])
        # xAvgCharWidth is the cell even with two-cell emoji, as terminals expect
        avg = m['advance']
    else:
        panose = bytes([2, 11, pan_weight, 3, 0, 0, 0, pan_letterform, 0, 0])
        advs = [g.advance for g in glyphs if g.advance > 0]
        avg = int(round(sum(advs) / len(advs)))
    os2 = struct.pack('>HhHHHhhhhhhhhhhh', 4, avg, weight, 5, 0,
                      650, 600, 0, 75, 650, 600, 0, 350, m['hair'], 300, 0)
    os2 += panose
    os2 += struct.pack('>IIII', 0x00000003, 0, 0, 0)   # Basic Latin, Latin-1
    os2 += b'NONE'
    os2 += struct.pack('>HHHhhhHHII', fs_sel, min(bmp), max(bmp),
                       m['ascent'], m['descent'], 0,
                       max(m['ascent'], ymax), max(-m['descent'], -ymin),
                       0x00000001, 0x80000000)  # cp 1252, cp 437
    os2 += struct.pack('>hhHHH', m['xheight'], m['cap'], 0, 32, 1)
    post = struct.pack('>IihhIIIII', 0x00030000, post_italic, m['underline_pos'], m['hair'],
                       1 if fixed_pitch else 0, 0, 0, 0, 0)
    psname = (family + '-' + style).replace(' ', '')
    name = _name({0: m.get('copyright', ''), 1: family, 2: style,
                  3: '%s;%s' % (version, psname), 4: family + ' ' + style,
                  5: 'Version ' + version, 6: psname})

    tables = {b'cmap': cmap, b'glyf': glyf, b'head': head, b'hhea': hhea,
              b'hmtx': hmtx, b'loca': struct.pack('>%dI' % len(loca), *loca),
              b'maxp': maxp, b'name': name, b'OS/2': os2, b'post': post}
    tables.update(extra)
    if kern:
        gid = {g.name: i for i, g in enumerate(glyphs)}
        tables[b'kern'] = _kern([(gid[a], gid[b], v) for a, b, v in kern])
    tags = sorted(tables)
    n = len(tags)
    es = n.bit_length() - 1
    sr = 16 * (1 << es)
    out = struct.pack('>IHHHH', 0x00010000, n, sr, es, 16 * n - sr)
    offset = 12 + 16 * n
    dirs, blobs = b'', b''
    head_off = None
    for t in tags:
        d = tables[t]
        if t == b'head':
            head_off = offset
        dirs += struct.pack('>4sIII', t, _checksum(d), offset, len(d))
        pad = d + b'\0' * ((4 - len(d) % 4) % 4)
        blobs += pad
        offset += len(pad)
    font = bytearray(out + dirs + blobs)
    adj = (0xB1B0AFBA - _checksum(bytes(font))) & 0xFFFFFFFF
    struct.pack_into('>I', font, head_off + 8, adj)
    return bytes(font)
