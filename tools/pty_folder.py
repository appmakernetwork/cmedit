"""Run upstream file-grid and transport tests against isolated Rust sessions."""
import os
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
if __name__=="__main__":
    with tempfile.TemporaryDirectory() as root:
        fv.WORK=root
        fv.S5=str(Path(root)/'s5')
        for name in sys.argv[1:] or cases:
            print(f"PTY folder {name}",flush=True)
            getattr(fv,"scenario_"+name)()
    print("Folder tests passed")
