//! Two front ends drive the same editor. A repaint of an unchanged native
//! window is free unless its contents were exposed by the window manager.
use super::{Decoder, Editor, Input, Key, Renderer, Terminal, terminal::Shells};
use crate::{
    platform::{
        gui::{self, Event, Window},
        pty,
    },
    render::gui::Surface,
};
use std::io::{self, Write};

pub(super) enum Display {
    Tty(Terminal, Box<Renderer>),
    Native {
        window: Window,
        surface: Box<Surface>,
        expose: bool,
        pending: bool,
    },
}
pub(super) enum Batch {
    Keys(Vec<Key>),
    Refresh,
    Idle,
    End,
}

impl Display {
    pub fn open(native: bool) -> io::Result<Self> {
        if native {
            Ok(Self::Native {
                window: Window::open()?,
                surface: Box::default(),
                expose: true,
                pending: false,
            })
        } else {
            Ok(Self::Tty(Terminal::enter()?, Box::default()))
        }
    }
    /// The ioctl provides a fallback cell size even on a silent host.
    /// Prefer an explicit CSI 16t answer and never infer graphics support.
    pub fn resize(&self, e: &mut Editor) -> bool {
        let old = e.caps.cell_size();
        let (rows, cols) = match self {
            Self::Tty(term, _) => {
                let (grid, cell) = term.geometry();
                e.caps.set_fallback_cell(cell);
                grid
            }
            Self::Native { window, .. } => {
                let (w, h) = window.size();
                ((h / gui::CELL.1).max(1), (w / gui::CELL.0).max(1))
            }
        };
        let changed = (rows, cols) != (e.rows, e.cols) || old != e.caps.cell_size();
        if changed {
            e.resize(rows, cols);
        }
        changed
    }
    pub fn invalidate(&mut self) {
        match self {
            Self::Tty(_, r) => r.invalidate(),
            Self::Native { expose, .. } => *expose = true,
        }
    }
    pub fn highlighting(&mut self) -> &mut crate::render::highlight::Highlight {
        match self {
            Self::Tty(_, r) => &mut r.highlight,
            Self::Native { surface, .. } => &mut surface.highlight,
        }
    }
    pub fn needs_glyphs(&self) -> bool {
        match self {
            Self::Tty(_, r) => r.needs_glyphs(),
            Self::Native { surface, .. } => surface.needs_glyphs(),
        }
    }
    pub fn pending(&self) -> bool {
        matches!(self, Self::Native { pending: true, .. })
    }
    pub fn graphics_stats(&self) -> crate::render::transport::Stats {
        match self {
            Self::Tty(_, r) => r.graphics_stats,
            Self::Native { .. } => Default::default(),
        }
    }
    pub fn frame(
        &mut self,
        e: &Editor,
        out: &mut impl Write,
        local: Option<&mut dyn crate::render::transport::Local>,
    ) -> io::Result<usize> {
        match self {
            Self::Tty(_, r) => {
                let bytes = r.frame_with_local(e, local).as_bytes();
                out.write_all(bytes)?;
                out.flush()?;
                Ok(bytes.len())
            }
            Self::Native {
                window,
                surface,
                expose,
                pending,
            } => {
                let prefix = if e.doc().modified() { "● " } else { "" };
                window.title(&format!("{prefix}{} — CMeDit", e.doc().name()));
                let size = window.size();
                let damage = surface.frame(e, size, *expose || *pending);
                *expose = false;
                if !damage.is_empty() {
                    *pending = !window.present(surface.image(), &damage)?;
                    if !*pending {
                        return Ok(damage.iter().map(|r| r.w * r.h * 4).sum());
                    }
                }
                Ok(0)
            }
        }
    }
    pub fn finish(&self, out: &mut impl Write) {
        if let Self::Tty(_, r) = self {
            let _ = out.write_all(r.teardown().as_bytes());
        }
    }
    pub fn read(
        &mut self,
        decoder: &mut Decoder,
        data: &mut [u8],
        timeout: i32,
        shells: &Shells,
    ) -> io::Result<Batch> {
        match self {
            Self::Tty(term, _) => Ok(match pty::wait(term, data, timeout, shells.streams())? {
                Input::Child => Batch::Idle,
                Input::Eof => Batch::End,
                Input::Timeout if timeout > 0 && decoder.waiting() => {
                    Batch::Keys(decoder.feed(&[], true))
                }
                Input::Timeout => Batch::Idle,
                Input::Bytes(n) => Batch::Keys(decoder.feed(&data[..n], false)),
            }),
            Self::Native {
                window,
                expose,
                pending,
                ..
            } => {
                let wait = if *pending || shells.streams().next().is_some() {
                    timeout.min(8)
                } else {
                    timeout
                };
                Ok(match window.poll(wait) {
                    Event::Idle => Batch::Idle,
                    Event::Expose => {
                        *expose = true;
                        Batch::Refresh
                    }
                    Event::Disconnect => Batch::End,
                    Event::Input(key) => Batch::Keys(vec![key]),
                })
            }
        }
    }
}
