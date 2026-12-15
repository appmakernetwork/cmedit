use crate::{
    editor::Filter,
    jobs::Cancellation,
    platform::process::{filter_output, shell},
};
use std::time::{Duration, Instant};

pub(super) fn run(task: &Filter, stop: &Cancellation) -> Result<String, String> {
    let mut input = task.buffer.range(task.start, task.end);
    if task.newline {
        input.to_mut().push('\n')
    }
    let mut cmd = shell(&task.command);
    cmd.current_dir(&task.cwd);
    let out = filter_output(
        &mut cmd,
        input.as_bytes(),
        Instant::now() + Duration::from_secs(60),
        64 * 1024 * 1024,
        stop,
    )
    .map_err(|e| format!("Filter failed: {e}"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        let line = why.lines().next().unwrap_or_default();
        return Err(format!(
            "Filter failed ({}): {}",
            out.status
                .code()
                .map_or_else(|| out.status.to_string(), |n| format!("exit {n}")),
            crate::width::take_cells(line, 300)
        ));
    }
    if out.stdout.contains(&0) {
        return Err("Filter returned binary output".into());
    }
    String::from_utf8(out.stdout).map_err(|_| "Filter returned invalid UTF-8".into())
}
