"""Run upstream file-grid and transport tests against isolated Rust sessions."""
import os
import shutil
from pathlib import Path
import sys
import tempfile

sys.dont_write_bytecode=True
ref=Path(os.environ.get("REFERENCE","../cmedit")).resolve()
# The upstream PTY inherits the caller's display even with a private
# HOME. Never let it read or replace the desktop clipboard.
for key in ("DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "CMEDIT_SOCKET"):
    os.environ.pop(key, None)
sys.path.insert(0,str(ref/"docs/plans/bench"))
import pty_folderview as fv
import pty_journal as pj

pj.BINARY=str(Path("cmedit-rs").resolve())
make_home=fv.new_home

def link_config(root):
    config=Path(root)/".config"
    config.mkdir(exist_ok=True)
    if not (config/"cmedit-rs").is_symlink():
        (config/"cmedit-rs").symlink_to("cmedit",target_is_directory=True)

def home():
    root=Path(make_home())
    link_config(root)
    return str(root)

font_config=fv.terminal_font
def terminal_font(root):
    font_config(root)
    link_config(root)

fv.new_home=home
fv.terminal_font=terminal_font
cases="kitty sixel dumb ctxmenu dblclick reveal sync multiselect multiopen_async nav_backfwd term_here cutpaste copydup cut_sixel drag_tile drag_sixel drag_crumb drag_copy explorer_paste clash progress_cancel quit_replace path_field crumb_drop_cells typeahead details details_sixel sort_menu status_totals ctxmenu_gfx ctxmenu_sixel explorer_ctx_occlusion explorer_ctx_occlusion_sixel crumb_drop crumb_drop_sixel quicklook quicklook_sixel quicklook_details quicklook_details_sixel doc_thumbs doc_thumbs_sixel inline_rename inline_rename_sixel inline_fine inline_case_clash inline_keys inline_vanish inline_badname slow_unlink git_badges git_badges_sixel details_git_inline details_git_inline_sixel git_exit git_hostile git_dos follow_terminal".split()
def ranked_search(reply):
    root=home()
    s=None
    try:
        d=Path(fv.make_folder(root))
        (d/"child").mkdir()
        (d/"child"/"needle.md").write_text("document from a hit\n")
        (d/"alpha"/"needle.txt").write_text("another hit\n")
        (d/"target").mkdir()
        (d/"target"/"needle.bin").write_bytes(b"skip this")
        s=fv.fo_start(root,str(d),reply)
        def expect(needle):
            fv.check(s.until(lambda:fv.has(s,needle),6),f"missing {needle!r}\n{fv.screen_text(s)}")
        def send(data):
            fv.key(s,data,0.10)
        send(b"/needle")
        expect("2 matches")
        expect("needle.md")
        expect("needle.txt")
        fv.check(not fv.has(s,"Go to File"),"folder search opened a separate picker")
        send(fv.CTRL2)
        expect("Folder")
        # The filesystem walker has no dates or byte sizes. Distinguish
        # same-name results by their relative parent folder instead.
        def row():
            return next((line for line in fv.screen_text(s).splitlines()[3:]
                         if "needle.md" in line and "child" in line),"")
        fv.check(s.until(row,4) and "0 B" not in row(),fv.screen_text(s))
        send(b"\x18")
        expect("Search this folder")
        send(b"\x1b[200~need\r\nle.md\x1b[201~")
        expect("1 match")
        # A temporary Ctrl+P must leave this query and its result intact.
        send(b"\x10inner")
        expect("Go to File")
        expect("inner.txt")
        send(fv.ESC)
        expect("child/needle.md")
        send(fv.DOWN)
        send(b" ")
        expect("document from a hit")
        send(fv.ESC)
        expect("child/needle.md")
        send(fv.F2)
        expect("Rename")
        send(b"needle-new.md\r")
        fv.check(s.until(lambda:(d/"child"/"needle-new.md").is_file(),6),fv.screen_text(s))
        fv.check(not (d/"needle-new.md").exists(),"a nested rename moved the file to the root")
        expect("child/needle-new.md")
        send(fv.ENTER)
        expect("document from a hit")
        send(b"\x1b,")
        expect("child/needle-new.md")
        send(fv.ESC)
        expect("Modified")
        fv.check(not fv.has(s,"2 matches"),"stale search after Escape")
        fv.check((d/"child"/"needle-new.md").read_text()=="document from a hit\n","input changed")
    finally:
        if s:
            s.close()
        shutil.rmtree(root,ignore_errors=True)


def header_zoom(reply):
    root, s = home(), None
    try:
        s = fv.fo_start(root, fv.make_folder(root), reply)

        def press(label, row):
            x = "".join(s.screen.grid[row]).find(label)
            fv.check(x >= 0, f"missing {label!r}\n{fv.screen_text(s)}")
            fv.click_at(s, (x + 2, row + 1))

        def alpha():
            return fv.tile_label(s, "alpha")

        original = alpha()
        fv.check(original is not None, fv.screen_text(s))
        press("[+]", 1)
        fv.check(s.until(lambda: alpha() and alpha()[1] == original[1] + 2, 4),
                 "zoom did not increase icon height\n" + fv.screen_text(s))
        press("[-]", 1)
        fv.check(s.until(lambda: alpha() == original, 4), fv.screen_text(s))
        # Neither reply advertises Ctrl+digit. The footer button should
        # still switch layouts and the disabled zoom should stay inert.
        press("Details", fv.ROWS - 1)
        fv.check(s.until(lambda: fv.has(s, "Modified"), 4), fv.screen_text(s))
        press("[+]", 1)
        press("Grid", fv.ROWS - 1)
        fv.check(s.until(lambda: alpha() == original, 4), fv.screen_text(s))
    finally:
        if s:
            s.close()
        shutil.rmtree(root, ignore_errors=True)


cases.extend(["search_kitty","search_sixel","header_kitty","header_sixel"])
if __name__=="__main__":
    with tempfile.TemporaryDirectory() as root:
        fv.WORK=root
        fv.S5=str(Path(root)/'s5')
        for name in sys.argv[1:] or cases:
            print(f"PTY folder {name}",flush=True)
            if name in ("search_kitty","search_sixel"):
                ranked_search(fv.ie.KITTY_REPLY if name=="search_kitty" else fv.ie.SIXEL_REPLY)
            elif name in ("header_kitty", "header_sixel"):
                header_zoom(fv.ie.KITTY_REPLY if name=="header_kitty" else fv.ie.SIXEL_REPLY)
            else:
                getattr(fv,"scenario_"+name)()
    print("Folder tests passed")
