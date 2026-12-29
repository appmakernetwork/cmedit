//! All external editor tools use an explicit deadline. This backend leaves
//! them unavailable until the Windows adapter supports cancellable pipes.
use crate::jobs::Cancellation;
use std::{
    io,
    process::{Command, Output},
    time::Instant,
};
pub fn capture(
    _: &mut Command,
    _: &[u8],
    _: Instant,
    _: usize,
    _: &Cancellation,
) -> io::Result<Output> {
    Err(io::ErrorKind::Unsupported.into())
}
pub(crate) use capture as filter_output;
pub(crate) fn status_output(
    cmd: &mut Command,
    deadline: Instant,
    limit: usize,
    stop: &Cancellation,
) -> io::Result<Output> {
    capture(cmd, &[], deadline, limit, stop)
}
pub fn shell(command: &str) -> Command {
    let mut cmd = Command::new("cmd.exe");
    cmd.args(["/D", "/C", command]);
    cmd
}

pub fn executable(_: &std::fs::Metadata) -> bool {
    false
}
