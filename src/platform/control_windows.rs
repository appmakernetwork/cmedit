//! The Windows terminal backend has no nested shell control socket.
use std::{io, path::PathBuf, process::Command};
pub fn client() -> Result<bool, String> {
    Ok(false)
}
pub struct Server;
impl Server {
    pub fn open(_: Option<PathBuf>) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn integration(&self, _: &mut Command, _: &std::path::Path) -> Option<String> {
        None
    }
    pub fn configure(&self, _: &mut Command) {}
    pub fn pending(&self) -> bool {
        false
    }
    pub fn sweep(&mut self, _: impl Fn(u64) -> bool) -> bool {
        false
    }
    pub fn receive(&mut self) -> Option<(usize, crate::control::Request)> {
        None
    }
    pub fn respond(&mut self, _: usize, _: Result<Option<u64>, String>) {}
}
pub fn random(_: usize) -> io::Result<String> {
    Err(io::ErrorKind::Unsupported.into())
}
