use super::{config_path, store};
use crate::{config::Config, settings};
use std::io;
const MAX_CONFIG: u64 = 1024 * 1024;
pub fn read() -> io::Result<String> {
    let path = config_path().ok_or_else(|| io::Error::other("No configuration directory"))?;
    match store::read_limited(&path, MAX_CONFIG) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        other => other,
    }
}
pub(super) fn write(cfg: &Config) -> io::Result<()> {
    let path = config_path().ok_or_else(|| io::Error::other("No configuration directory"))?;
    let text = settings::rewrite(&read()?, cfg);
    if text.len() as u64 > MAX_CONFIG {
        return Err(io::Error::other("Config file is over 1 MiB"));
    }
    store::atomic(&path, text.as_bytes())
}
