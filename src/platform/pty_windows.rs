//! The reference Windows build has no integrated PTY. Leave the editor
//! usable if the panel command is invoked on a platform without this backend.
use super::{Input, Terminal};
use crate::terminal::Signal;
use std::{io, process::Command};
pub struct Pty;
impl Pty {
    pub fn spawn(_: Command, _: usize, _: usize, _: Option<(usize, usize)>) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Integrated shell unavailable on Windows",
        ))
    }
    pub fn id(&self) -> u32 {
        0
    }
    pub fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Ok(0)
    }
    pub fn job(&self) -> Option<u32> {
        None
    }
    pub fn signal(&mut self, _: Signal, _: Option<u32>) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn status(&mut self) -> io::Result<Option<i32>> {
        Ok(Some(1))
    }
    pub fn resize(&self, _: usize, _: usize, _: Option<(usize, usize)>) -> io::Result<()> {
        Ok(())
    }
}
pub fn wait<'a>(
    term: &mut Terminal,
    bytes: &mut [u8],
    timeout: i32,
    _: impl Iterator<Item = (&'a Pty, bool)>,
) -> io::Result<Input> {
    term.read(bytes, timeout)
}
