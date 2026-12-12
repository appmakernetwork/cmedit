"""PTY verification of optional Kitty Full Graphics Mode (plan 0049 Phases 1 & 2,
docs/architecture/render-terminal.md).

Drives the real ./cmedit binary over a pseudo-terminal and checks:

  a. kitty_text: `cmedit --text-render=kitty sample.hs` on a kitty terminal
     starts immediately with embedded CMeDit Mono (zero disk wait), uploads
     per-row text strips [2100000000..2350000000) at z=0 and full-screen
     graphical UI chrome [2350000000..2390000000) at z=0/z=1, enables
     SGR-Pixels (?1016h); typing 1 character uploads only 1 new text strip;
     smooth sub-cell wheel scrolling emits non-zero Y= offset + vertical y=/h=
     crop and 0 new text uploads on return; Ctrl+= zooms with status-bar %
     indicator and Ctrl+0 resets; opening the menu bar (F10 + Down) renders a
     graphical z=2 dropdown popup [2390000000..2400000000) and Esc dismisses
     it with 0 uploads.
  b. view_menu_toggle: `cmedit sample.hs` starts in default terminal mode
     (0 graphics uploads); View -> Full Graphics Mode toggles it ON live
     (immediate CMeDit Mono strips + UI chrome + ?1016h); toggling it back OFF
     via View menu tears down all Kitty images (d=I) and disables ?1016l.
  c. dumb_fallback: `cmedit --text-render=kitty sample.hs` on a dumb terminal
     (no capability replies) emits 0 kitty graphics escapes, renders normal
     cell text, and prunes "Full Graphics Mode" from the View menu.
"""

import os
import re
import shutil
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pty_svg as ps  # noqa: E402
import pty_imageedit as ie  # noqa: E402

WORK = os.path.expanduser("~/.cache/cmedit-work")
TEXT_FIRST_ID   = 2100000000
TEXT_LAST_ID    = 2350000000
CHROME_FIRST_ID = 2350000000
CHROME_LAST_ID  = 2390000000
POPUP_FIRST_ID  = 2390000000
POPUP_LAST_ID   = 2400000000

UPLOAD = re.compile(rb"\x1b_Ga=t,f=32,(?:o=z,|t=.,)?q=2,i=(\d+)")
PLACE_AT = re.compile(
    rb"\x1b_Ga=p,q=2,C=1,i=(\d+),p=(\d+),x=(\d+),y=(\d+),w=(\d+),h=(\d+),X=(\d+),Y=(\d+),z=(\d+)"
)
UNPLACE = re.compile(rb"\x1b_Ga=d,d=i,q=2,i=(\d+),p=(\d+)")
DELETE_IMG = re.compile(rb"\x1b_Ga=d,d=I,q=2,i=(\d+)")

check = ps.check
key = ie.key
ESC = b"\x1b"
DOWN = b"\x1b[B"
F10 = b"\x1b[21~"
ALT_V = b"\x1bv"
# CSI u sequences for Ctrl+= (codepoint 61, mod 5) and Ctrl+0 (codepoint 48, mod 5)
CTRL_EQ = b"\x1b[61;5u"
CTRL_ZERO = b"\x1b[48;5u"


def new_home():
    os.makedirs(WORK, exist_ok=True)
    return tempfile.mkdtemp(prefix="cmedit-textoverlay-", dir=WORK)


def make_sample(home):
    p = os.path.join(home, "sample.hs")
    lines = [
        f"val{i:03d} :: Int -> Int\nval{i:03d} x = x + {i} -- comment line {i}\n\n"
        for i in range(1, 60)
    ]
    with open(p, "w") as f:
        f.writelines(lines)
    return p


def uploads_in(s, lo, hi, since=0):
    return [
        int(m.group(1))
        for m in UPLOAD.finditer(s.raw, since)
        if lo <= int(m.group(1)) < hi
    ]


def places_in(s, lo, hi, since=0):
    return [
        m
        for m in PLACE_AT.finditer(s.raw, since)
        if lo <= int(m.group(1)) < hi
    ]


def deletes_in(s, lo, hi, since=0):
    return [
        int(m.group(1))
        for m in DELETE_IMG.finditer(s.raw, since)
        if lo <= int(m.group(1)) < hi
    ]


def screen_text(s):
    return "\n".join("".join(r) for r in s.screen.grid)


def scenario_kitty_text():
    home = new_home()
    s = None
    try:
        p = make_sample(home)
        s = ie.session(home, ["--text-render=kitty", p], ie.KITTY_REPLY)
        check(s.until(lambda: "val001" in screen_text(s), 15), "file never appeared")
        check(
            s.until(lambda: len(places_in(s, TEXT_FIRST_ID, TEXT_LAST_ID)) >= 10, 15),
            "kitty text strips never placed (got %d)" % len(places_in(s, TEXT_FIRST_ID, TEXT_LAST_ID)),
        )
        ie.wait_quiet(s, 0.8)
        t_ups0 = uploads_in(s, TEXT_FIRST_ID, TEXT_LAST_ID)
        c_ups0 = uploads_in(s, CHROME_FIRST_ID, CHROME_LAST_ID)
        t_pls0 = places_in(s, TEXT_FIRST_ID, TEXT_LAST_ID)
        c_pls0 = places_in(s, CHROME_FIRST_ID, CHROME_LAST_ID)
        check(len(t_ups0) > 0, "expected text strip uploads")
        check(len(c_ups0) >= 3, "expected graphical UI chrome uploads (bars/scrollbars), got %d" % len(c_ups0))
        check(all(int(m.group(9)) == 0 for m in t_pls0), "expected z=0 on all text strips")
        check(any(int(m.group(9)) == 1 for m in c_pls0), "expected z=1 on chrome bars")
        check(b"\x1b[?1016h" in s.raw, "expected SGR-Pixels (?1016h) enabled in Full Graphics Mode")

        # Typing 1 character uploads only 1 new text strip.
        mark = len(s.raw)
        key(s, b"Z")
        check(s.until(lambda: "Zval001" in screen_text(s), 5), "typed char not rendered")
        ie.wait_quiet(s, 0.5)
        ups_type = uploads_in(s, TEXT_FIRST_ID, TEXT_LAST_ID, mark)
        check(len(ups_type) == 1,
              "typing 1 char should upload 1 text strip, got %d" % len(ups_type))

        # Smooth sub-cell wheel scroll down and back up: emits non-zero Y= offset
        # and vertical y=/h= crop, and 0 new text uploads on return!
        # Note: SGR-Pixels (?1016h) is active so mouse coordinates are pixels (100;100).
        WHEEL_DN = b"\x1b[<65;100;100M"
        WHEEL_UP = b"\x1b[<64;100;100M"
        key(s, DOWN)
        ie.wait_quiet(s, 0.3)
        mark_dn = len(s.raw)
        key(s, WHEEL_DN)
        ie.wait_quiet(s, 0.4)
        pls_dn = places_in(s, TEXT_FIRST_ID, TEXT_LAST_ID, mark_dn)
        has_subcell = any(int(m.group(8)) > 0 or int(m.group(4)) > 0 for m in pls_dn)
        check(has_subcell, "smooth wheel scroll should emit sub-cell Y= offset or y= crop")

        mark_up = len(s.raw)
        key(s, WHEEL_UP)
        ie.wait_quiet(s, 0.4)
        ups_back = uploads_in(s, TEXT_FIRST_ID, TEXT_LAST_ID, mark_up)
        pls_back = places_in(s, TEXT_FIRST_ID, TEXT_LAST_ID, mark_up)
        check(len(ups_back) == 0,
              "smooth scroll back to resident strips should emit 0 text uploads, got %d" % len(ups_back))
        check(len(pls_back) >= 10,
              "smooth scroll back should reposition placements, got %d" % len(pls_back))

        # Font zoom via Ctrl+= (115% badge in status bar) and reset via Ctrl+0.
        key(s, CTRL_EQ)
        check(s.until(lambda: "115%" in screen_text(s), 5), "Ctrl+= did not zoom to 115%")
        ie.wait_quiet(s, 0.4)
        key(s, CTRL_ZERO)
        check(s.until(lambda: "115%" not in screen_text(s), 5), "Ctrl+0 did not reset zoom")
        ie.wait_quiet(s, 0.4)

        # Menu bar dropdown renders graphically at z=2; Esc dismisses with 0 uploads!
        mark_menu = len(s.raw)
        key(s, F10, 0.2)
        key(s, DOWN, 0.3)
        check(
            s.until(lambda: len(places_in(s, POPUP_FIRST_ID, POPUP_LAST_ID, mark_menu)) > 0, 5),
            "menu dropdown did not render graphical z=2 popup",
        )
        ie.wait_quiet(s, 0.4)
        pop_pls = places_in(s, POPUP_FIRST_ID, POPUP_LAST_ID, mark_menu)
        check(all(int(m.group(9)) == 2 for m in pop_pls), "expected z=2 on graphical dropdown popup")

        mark_esc = len(s.raw)
        key(s, ESC)
        ie.wait_quiet(s, 0.4)
        ups_esc = uploads_in(s, TEXT_FIRST_ID, POPUP_LAST_ID, mark_esc)
        check(len(ups_esc) == 0,
              "closing graphical dropdown should emit 0 uploads, got %d" % len(ups_esc))

        print(
            f"  cold_text={len(t_ups0)}, cold_chrome={len(c_ups0)}, "
            f"type_text={len(ups_type)}, scrollback_text={len(ups_back)}, "
            f"scrollback_moves={len(pls_back)}, popup_z2={len(pop_pls)}, esc_ups={len(ups_esc)}"
        )
    finally:
        if s is not None:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_image_chrome():
    """Full Graphics can be enabled while a picture is already open."""
    home = new_home()
    s = None
    try:
        path = os.path.join(home, "photo.png")
        ie.make_picture(path)
        s = ie.session(home, [path], ie.KITTY_REPLY)
        check(s.until(lambda: ie.PLACE.search(s.raw), 15), "no bitmap")
        ie.wait_quiet(s)
        key(s, ALT_V)
        mark = len(s.raw)
        key(s, b"g")
        ie.wait_quiet(s)
        check(ie.PLACE.search(s.raw, mark), "no picture after toggle")
        check(len(places_in(s, CHROME_FIRST_ID, CHROME_LAST_ID, mark)) >= 3,
              "missing graphical bars on image")
        check(not places_in(s, TEXT_FIRST_ID, TEXT_LAST_ID, mark),
              "text strips covered the image")
        mark = len(s.raw)
        key(s, b"\x1bf")
        check(s.until(lambda: places_in(s, POPUP_FIRST_ID, POPUP_LAST_ID, mark), 5),
              "no graphical File menu")
        key(s, ESC)
        ie.wait_quiet(s)
        check(b"Ga=d,d=A" not in s.raw[mark:] and not ie.PLACE.search(s.raw, mark),
              "opening a dropdown removed or retransmitted the picture")
        mark = len(s.raw)
        key(s, b"e")
        check(s.until(lambda: b"i=99998" in s.raw[mark:], 5), "no floating tools")
        check(places_in(s, CHROME_FIRST_ID, CHROME_LAST_ID, mark), "no edit-mode chrome")
        ie.wait_quiet(s)
        box = ie.kitty_box(bytes(s.raw))
        mark = len(s.raw)
        ie.right_click(s, box.at(.5, .5))
        check(s.until(lambda: places_in(s, POPUP_FIRST_ID, POPUP_LAST_ID, mark), 5),
              "no graphical image context menu")
        key(s, ESC)
        ie.wait_quiet(s)
        check(b"Ga=d,d=A" not in s.raw[mark:] and not ie.PLACE.search(s.raw, mark),
              "context menu disrupted the picture")
        key(s, b"e")
        key(s, ALT_V)
        mark = len(s.raw)
        key(s, b"g")
        ie.wait_quiet(s)
        check(deletes_in(s, CHROME_FIRST_ID, CHROME_LAST_ID, mark),
              "disabling graphics left the bars up")
    finally:
        if s is not None:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_document_chrome():
    """PDF bands and SVG pictures remain visible alongside graphical bars."""
    import pty_hints as hints
    for kind in ("pdf", "svg"):
        s = None
        if kind == "pdf":
            home, path = hints.pdf_home()
        else:
            home = new_home()
            path = os.path.join(home, "picture.svg")
            with open(path, "w") as f:
                f.write('<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80">'
                        '<rect width="100" height="50" fill="red"/></svg>')
        try:
            s = ie.session(home, ["--text-render=kitty", path], ie.KITTY_REPLY)
            check(s.until(lambda: (places_in(s, 100000, 2000000000) if kind == "pdf"
                                   else ie.PLACE.search(s.raw)), 20), "no " + kind + " pixels")
            ie.wait_quiet(s)
            check(len(places_in(s, CHROME_FIRST_ID, CHROME_LAST_ID)) >= 2,
                  "no graphical bars on " + kind)
            mark = len(s.raw)
            key(s, ALT_V)
            check(s.until(lambda: places_in(s, POPUP_FIRST_ID, POPUP_LAST_ID, mark), 5),
                  "no graphical View menu on " + kind)
            check(not places_in(s, TEXT_FIRST_ID, TEXT_LAST_ID, mark),
                  "text strips appeared on " + kind)
        finally:
            if s is not None:
                s.close()
            shutil.rmtree(home, ignore_errors=True)


def scenario_folder_chrome():
    """The folder renderer still owns its tiles and its context menu."""
    import pty_folderview as fv
    home = new_home()
    s = None
    try:
        folder = fv.make_folder(home)
        s = ie.session(home, ["--text-render=kitty", folder], ie.KITTY_REPLY)
        check(s.until(lambda: any(int(m.group(3)) >= fv.FIRST_ID
                                  for m in fv.CUP_PLACE.finditer(s.raw)), 15), "no folder tiles")
        ie.wait_quiet(s)
        check(places_in(s, CHROME_FIRST_ID, CHROME_LAST_ID), "no folder chrome")
        tile = next(m for m in fv.CUP_PLACE.finditer(s.raw)
                    if int(m.group(3)) >= fv.FIRST_ID and 2 <= int(m.group(4)) < 100000)
        x, y = int(tile.group(2)) + 1, int(tile.group(1)) + 1
        mark = len(s.raw)
        key(s, ie.mouse(2, x, y) + ie.mouse(2, x, y, release=True))
        check(s.until(lambda: any(fv.MENU_FIRST_ID <= int(m.group(1)) < fv.MENU_LAST_ID
                                  and int(m.group(2)) == fv.MENU_SLOT
                                  for m in fv.PLACE_MENU.finditer(s.raw, mark)), 5),
              "no folder context menu")
        check(not places_in(s, POPUP_FIRST_ID, POPUP_LAST_ID, mark), "duplicate context menu")
        check(not places_in(s, TEXT_FIRST_ID, TEXT_LAST_ID, mark), "text strips covered the tiles")
        key(s, ESC)
        key(s, b"\x0c")
        key(s, b"\t")
        ie.wait_quiet(s)
        mark = len(s.raw)
        key(s, b"\t")
        check(s.until(lambda: len(places_in(s, CHROME_FIRST_ID, CHROME_LAST_ID, mark)) >= 4, 5),
              "no graphical Ctrl+L path suggestions")
        key(s, b"\t")
        check(s.until(lambda: "~/proj/alpha/" in fv.header(s), 5), "Tab failed to select a path")
    finally:
        if s is not None:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_view_menu_toggle():
    home = new_home()
    s = None
    try:
        p = make_sample(home)
        s = ie.session(home, [p], ie.KITTY_REPLY)
        check(s.until(lambda: "val001" in screen_text(s), 15), "file never appeared")
        ie.wait_quiet(s, 0.6)
        check(len(uploads_in(s, TEXT_FIRST_ID, POPUP_LAST_ID)) == 0,
              "default terminal mode should emit 0 graphics uploads")

        # Open View menu (Alt+V) -> see "Full Graphics Mode: off" -> press 'g' to turn ON!
        key(s, ALT_V, 0.2)
        check(s.until(lambda: "Full Graphics Mode: off" in screen_text(s), 5),
              "View menu missing 'Full Graphics Mode: off' in Kitty")
        mark_on = len(s.raw)
        key(s, b"g")
        check(
            s.until(lambda: len(places_in(s, TEXT_FIRST_ID, TEXT_LAST_ID, mark_on)) >= 10, 10),
            "toggling Full Graphics Mode ON did not place text strips",
        )
        ie.wait_quiet(s, 0.5)
        t_on = uploads_in(s, TEXT_FIRST_ID, TEXT_LAST_ID, mark_on)
        c_on = uploads_in(s, CHROME_FIRST_ID, CHROME_LAST_ID, mark_on)
        check(len(t_on) > 0 and len(c_on) >= 3,
              f"expected text + chrome uploads on live toggle (got text={len(t_on)}, chrome={len(c_on)})")
        check(b"\x1b[?1016h" in s.raw[mark_on:], "expected ?1016h enabled on toggle ON")

        # Open View menu again -> see "Full Graphics Mode: on" -> press 'g' to turn OFF!
        mark_before_off = len(s.raw)
        key(s, ALT_V, 0.2)
        check(s.until(lambda: "Full Graphics Mode: on" in screen_text(s), 5),
              "View menu missing 'Full Graphics Mode: on' when enabled")
        mark_off = len(s.raw)
        key(s, b"g")
        check(
            s.until(lambda: len(deletes_in(s, TEXT_FIRST_ID, POPUP_LAST_ID, mark_off)) > 0, 5),
            "toggling Full Graphics Mode OFF did not delete Kitty images",
        )
        ie.wait_quiet(s, 0.4)
        dels = deletes_in(s, TEXT_FIRST_ID, POPUP_LAST_ID, mark_off)
        check(b"\x1b[?1016l" in s.raw[mark_before_off:] and b"\x1b[?1016h" not in s.raw[mark_off:],
              "expected ?1016l disabled and not re-enabled after toggle OFF")
        print(f"  live toggle ON: text={len(t_on)}, chrome={len(c_on)}; toggle OFF: freed={len(dels)}")
    finally:
        if s is not None:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_dumb_fallback():
    home = new_home()
    s = None
    try:
        p = make_sample(home)
        s = ie.session(home, ["--text-render=kitty", p], reply=b"", decrqm=None)
        check(s.until(lambda: "val001" in screen_text(s), 15), "file never appeared on dumb tty")
        ie.wait_quiet(s, 0.6)
        check(len(uploads_in(s, TEXT_FIRST_ID, POPUP_LAST_ID)) == 0
              and len(places_in(s, TEXT_FIRST_ID, POPUP_LAST_ID)) == 0,
              "dumb terminal should emit 0 kitty text/chrome escapes")
        # View menu must prune "Full Graphics Mode" on non-Kitty terminals.
        key(s, ALT_V, 0.2)
        check(s.until(lambda: "Word Wrap" in screen_text(s), 5), "View menu did not open on dumb tty")
        check("Full Graphics Mode" not in screen_text(s) and "Prose View" not in screen_text(s),
              "View menu should prune 'Full Graphics Mode' and 'Prose View' on dumb terminal")
        print("  dumb terminal: 0 kitty escapes, View menu pruned Full Graphics Mode & Prose View")
    finally:
        if s is not None:
            s.close()
        shutil.rmtree(home, ignore_errors=True)



def make_markdown(home):
    p = os.path.join(home, "notes.md")
    lines = [
        "# Phase Three Prose Heading\n",
        "## Mixed-Size Section\n",
        "### Smaller Heading\n",
        "Proportional **bold**, *italic*, `inline code`, ~~strike~~, and [link](https://example.com).\n",
        "> Quoted prose paragraph with left accent bar.\n",
        "- First bullet item\n",
        "---\n",
        "```haskell\n",
        "main :: IO ()\n",
        "main = putStrLn \"hello\"\n",
        "```\n",
    ] + [f"Paragraph line {i:02d} with **emphasis** and `code_{i}`.\n" for i in range(1, 35)]
    with open(p, "w") as f:
        f.writelines(lines)
    return p


def scenario_modal_cards():
    """Open dialogs over Prose View without tearing down its rendered rows."""
    home = new_home()
    s = None
    try:
        path = make_markdown(home)
        with open(os.path.join(home, "aaa.bin"), "wb") as f:
            f.write(b"binary\0content")
        s = ie.session(home, ["--prose", path], ie.KITTY_REPLY)
        check(s.until(lambda: len(places_in(s, TEXT_FIRST_ID, TEXT_LAST_ID)) >= 5, 15),
              "no graphical document")
        ie.wait_quiet(s)

        def card(label, *keys):
            mark = len(s.raw)
            for k in keys:
                key(s, k, .2)
            def cards():
                return [m for m in places_in(s, POPUP_FIRST_ID, POPUP_LAST_ID, mark)
                        if int(m.group(9)) == 6]
            check(s.until(cards, 6), label + " has no graphical card")
            ie.wait_quiet(s, .2)
            check(not deletes_in(s, TEXT_FIRST_ID, CHROME_FIRST_ID, mark),
                  label + " tore down the document")
            return int(cards()[-1].group(1))

        def dismiss(iid):
            mark = len(s.raw)
            key(s, ESC)
            check(s.until(lambda: any(int(m.group(1)) == iid
                                      for m in UNPLACE.finditer(s.raw, mark)), 5),
                  "dialog remained on screen after Esc")
            ie.wait_quiet(s, .2)

        card("Open Folder", b"\x1bf", b"f")
        dismiss(card("browser selection", DOWN))
        card("Find", b"\x06")
        dismiss(card("typing in Find", b"x"))
        for label,keys in [("Replace", [b"\x12"]), ("Settings", [b"\x1bf", b"t"]),
                           ("Go to Line", [b"\x07"]), ("Quick Open", [b"\x10"]),
                           ("Keyboard Help", [b"\x1bOP"])]:
            dismiss(card(label, *keys))
        card("Settings", b"\x1bf", b"t")
        card("Settings values", b"\x1b[1;3B")
        card("Settings highlight", DOWN)
        dismiss(card("return to Settings", ESC))
        card("Open File", b"\x0f")
        card("select binary", DOWN)
        dismiss(card("error opening binary", ie.ENTER))
        check("Prose" in ie.status_row(s), "closing the error lost Prose View")
    finally:
        if s is not None:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_workspace_graphics():
    """Workspace search uses cached graphical rows, including the field caret."""
    home = new_home()
    s = None
    try:
        path = make_markdown(home)
        s = ie.session(home, ["--prose", path], ie.KITTY_REPLY)
        check(s.until(lambda: places_in(s, TEXT_FIRST_ID, TEXT_LAST_ID), 15), "no document")
        ie.wait_quiet(s)
        mark = len(s.raw)
        key(s, b"\x1bOS")
        check(s.until(lambda: "SEARCH" in screen_text(s), 5), "search did not open")
        ie.wait_quiet(s)
        rows = places_in(s, CHROME_FIRST_ID, CHROME_LAST_ID, mark)
        check(len(rows) > 10, "search body has no graphical rows")
        mark = len(s.raw)
        key(s, b"hello")
        ie.wait_quiet(s)
        check(0 < len(uploads_in(s, CHROME_FIRST_ID, CHROME_LAST_ID, mark)) < len(rows),
              "field edit failed to reuse search rows")
        mark = len(s.raw)
        key(s, ie.ENTER)
        check(s.until(lambda: "1 result in 1 file" in screen_text(s), 8), "no search results")
        check(places_in(s, CHROME_FIRST_ID, CHROME_LAST_ID, mark), "no graphical results")
        mark = len(s.raw)
        key(s, ESC)
        check(s.until(lambda: places_in(s, TEXT_FIRST_ID, TEXT_LAST_ID, mark), 6),
              "search did not restore the document")
    finally:
        if s is not None:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_prose_lint():
    """An asynchronous result must update the code row, not just the status."""
    from pty_folderview import decode_kitty_upload
    home = new_home()
    s = None
    old_path = os.environ["PATH"]
    try:
        path = os.path.join(home, "sample.py")
        with open(path, "w") as f:
            f.write("\nprint(missing_name)\n")
        # Keep this test runnable without installing Python development tools.
        if not shutil.which("ruff"):
            tool = os.path.join(home, "ruff")
            with open(tool, "w") as f:
                f.write("#!/bin/sh\nif ! grep -q '^missing_name =' ; then\n"
                        "  echo 'sample.py:2:7: F821 Undefined name missing_name'\nfi\n")
            os.chmod(tool, 0o700)
            os.environ["PATH"] = home + os.pathsep + old_path
        s = ie.session(home, ["--prose", path], ie.KITTY_REPLY)
        check(s.until(lambda: "ruff:" in ie.status_row(s), 12), "no lint results in Prose View")
        ie.wait_quiet(s, .3)
        check("Prose" in ie.status_row(s), "test did not enter Prose View")
        marked = []
        for iid in uploads_in(s, TEXT_FIRST_ID, TEXT_LAST_ID):
            row = decode_kitty_upload(bytes(s.raw), iid)
            if row is None:
                continue
            w, h, data = row
            # Yellow wave inside the code, past the tinted gutter.
            ink = [(x, y) for y in range(h//2, h) for x in range(50, min(180, w))
                   for j in [4*(y*w+x)] if min(data[j], data[j+1]) > data[j+2]+40]
            if len(ink) > 25 and len({y for _,y in ink}) >= 2:
                marked.append(iid)
        check(marked, "warning count appeared without a squiggle in the code")
        mark = len(s.raw)
        s.type("missing_name = 42")
        check(s.until(lambda: "ruff:" not in ie.status_row(s), 12), "unsaved fix did not clear lint")
        ie.wait_quiet(s, .3)
        check(any(int(m.group(1)) in marked for m in UNPLACE.finditer(s.raw, mark)),
              "fixed code still has the marked row placed")
    finally:
        os.environ["PATH"] = old_path
        if s is not None:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


def scenario_prose_markdown():
    home = new_home()
    s = None
    try:
        p = make_markdown(home)
        s = ie.session(home, [p], ie.KITTY_REPLY)
        check(s.until(lambda: "Phase Three Prose Heading" in screen_text(s), 15),
              "markdown file never appeared")
        ie.wait_quiet(s, 0.5)

        # Toggle Prose View ON via View menu (Alt+V -> v): auto-enables Full Graphics Mode!
        key(s, ALT_V, 0.2)
        check(s.until(lambda: "Prose View: off" in screen_text(s), 5),
              "View menu missing 'Prose View: off' in Kitty")
        mark_on = len(s.raw)
        key(s, b"v")
        check(s.until(lambda: "Prose" in screen_text(s), 10),
              "Prose badge never appeared in status bar")
        check(
            s.until(lambda: len(places_in(s, TEXT_FIRST_ID, TEXT_LAST_ID, mark_on)) >= 5, 10),
            "prose strips never placed",
        )
        ie.wait_quiet(s, 0.5)
        pls = places_in(s, TEXT_FIRST_ID, TEXT_LAST_ID, mark_on)
        heights = sorted({int(m.group(6)) for m in pls})
        check(len(heights) >= 3,
              f"expected mixed-size prose heights (H1 > H2 > Normal), got distinct h={heights}")

        # Smooth scroll down and back up (cursor off line 0 so scroll doesn't pull it):
        # 0 new uploads on return!
        WHEEL_DN = b"\x1b[<65;120;120M"
        WHEEL_UP = b"\x1b[<64;120;120M"
        key(s, DOWN)
        ie.wait_quiet(s, 0.3)
        key(s, WHEEL_DN)
        ie.wait_quiet(s, 0.4)
        mark_up = len(s.raw)
        key(s, WHEEL_UP)
        ie.wait_quiet(s, 0.4)
        ups_back = uploads_in(s, TEXT_FIRST_ID, TEXT_LAST_ID, mark_up)
        check(len(ups_back) == 0,
              f"prose scrollback should emit 0 new uploads, got {len(ups_back)}")

        # Toggle Prose View OFF via Alt+V -> v -> stays in Full Graphics Mode (monospace)
        key(s, ALT_V, 0.2)
        check(s.until(lambda: "Prose View: on" in screen_text(s), 5),
              "View menu missing 'Prose View: on' when active")
        key(s, b"v")
        check(s.until(lambda: "Prose view: off" in screen_text(s), 5),
              "Prose view did not report off after toggling")
        print(f"  prose mixed heights={heights}, scrollback_ups={len(ups_back)}")
    finally:
        if s is not None:
            s.close()
        shutil.rmtree(home, ignore_errors=True)


SCENARIOS = [
    ("image_chrome", scenario_image_chrome),
    ("document_chrome", scenario_document_chrome),
    ("folder_chrome", scenario_folder_chrome),
    ("kitty_text", scenario_kitty_text),
    ("view_menu_toggle", scenario_view_menu_toggle),
    ("prose_markdown", scenario_prose_markdown),
    ("prose_lint", scenario_prose_lint),
    ("modal_cards", scenario_modal_cards),
    ("workspace_graphics", scenario_workspace_graphics),
    ("dumb_fallback", scenario_dumb_fallback),
]


def main():
    only = set(sys.argv[1:])
    failed = 0
    for name, fn in SCENARIOS:
        if only and name not in only:
            continue
        print(name)
        try:
            fn()
            print("  PASS")
        except Exception as e:
            print(f"  FAIL: {e}")
            failed += 1
    print(f"{failed} failed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
