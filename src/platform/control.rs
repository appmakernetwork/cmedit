//! Private local control transport. Clients share the main event loop.
//! A length prefix does not cause an allocation until data actually arrives.
use crate::control::{self, CLOSED, Content, ERROR, HEADER, Item, MAX_TEXT, OK, Request};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_CLIENTS: usize = 64;
const MAX_PENDING: usize = 64 * 1024 * 1024;
const CHUNK: usize = 64 * 1024;
const BATCH: usize = 2 * 1024 * 1024;
unsafe extern "C" {
    fn geteuid() -> u32;
}
fn private(path: &Path, fix: bool) -> io::Result<()> {
    // SAFETY: geteuid returns the effective user ID without arguments.
    private_as(path, fix, unsafe { geteuid() })
}
fn private_as(path: &Path, fix: bool, uid: u32) -> io::Result<()> {
    if !path.is_absolute() {
        return Err(io::Error::other("Expected absolute runtime path"));
    }
    if fix {
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(path)?;
    }
    let m = path.symlink_metadata()?;
    if !m.is_dir() || m.uid() != uid {
        return Err(io::Error::other("Unsafe runtime directory"));
    }
    if m.mode() & 0o077 != 0 {
        if !fix {
            return Err(io::Error::other("Public runtime directory"));
        }
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}
pub fn random(n: usize) -> io::Result<String> {
    let mut data = vec![0; n];
    File::open("/dev/urandom")?.read_exact(&mut data)?;
    Ok(data.into_iter().map(|b| format!("{b:02x}")).collect())
}
// The original GPL shell hooks are embedded verbatim. No GHC dependency
// is required at build time, and no startup file in HOME is modified.
const HOOKS: &[(&str, &str)] = &[
    ("bashrc", include_str!("../shell/bashrc")),
    ("zsh/.zshenv", include_str!("../shell/zsh/.zshenv")),
    ("zsh/.zshrc", include_str!("../shell/zsh/.zshrc")),
    ("zsh/.zprofile", include_str!("../shell/zsh/.zprofile")),
    ("zsh/.zlogin", include_str!("../shell/zsh/.zlogin")),
    (
        "fish/fish/vendor_conf.d/cmedit.fish",
        include_str!("../shell/fish/fish/vendor_conf.d/cmedit.fish"),
    ),
];
const SUBDIRS: &[&str] = &["zsh", "fish", "fish/fish", "fish/fish/vendor_conf.d"];
struct Directory(PathBuf);
impl Directory {
    fn create(base: &Path) -> io::Result<Self> {
        let path = base.join(format!("cmedit-{}", random(8)?));
        fs::DirBuilder::new().mode(0o700).create(&path)?;
        let dir = Self(path);
        private(&dir.0, false)?;
        symlink(env::current_exe()?, dir.0.join("cmedit"))?;
        for name in SUBDIRS {
            fs::DirBuilder::new().mode(0o700).create(dir.0.join(name))?
        }
        for (name, body) in HOOKS {
            dir.write(name, body)?;
        }
        Ok(dir)
    }
    fn write(&self, file: &str, contents: &str) -> io::Result<PathBuf> {
        if !Path::new(file)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            return Err(io::Error::other("Expected a local shell hook name"));
        }
        let path = self.0.join(file);
        let mut f = OpenOptions::new()
            .write(true)
            .mode(0o600)
            .create_new(true)
            .open(&path)?;
        f.write_all(contents.as_bytes())?;
        Ok(path)
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        for (name, _) in HOOKS {
            let _ = fs::remove_file(self.0.join(name));
        }
        for name in SUBDIRS.iter().rev() {
            let _ = fs::remove_dir(self.0.join(name));
        }
        for file in ["cmedit", "ctl"] {
            let _ = fs::remove_file(self.0.join(file));
        }
        let _ = fs::remove_dir(&self.0);
    }
}
struct Peer {
    stream: UnixStream,
    data: Vec<u8>,
    since: Instant,
    wait: Option<u64>,
}
impl Peer {
    fn reply(&mut self, tag: u8, s: &str) -> bool {
        self.stream.write_all(&control::response(tag, s)).is_ok()
    }
    fn receive(&mut self, budget: &mut usize) -> io::Result<Option<Request>> {
        let mut scratch = [0u8; CHUNK];
        while *budget > 0 {
            let len = if self.data.len() < HEADER {
                HEADER
            } else {
                control::frame_len(&self.data).map_err(io::Error::other)?
            };
            if self.data.len() == len {
                return Request::decode(&self.data)
                    .map(Some)
                    .map_err(io::Error::other);
            }
            let capacity = (len - self.data.len()).min(CHUNK).min(*budget);
            match self.stream.read(&mut scratch[..capacity]) {
                Ok(0) => return Err(io::Error::other("Truncated request")),
                Ok(n) => {
                    *budget -= n;
                    self.data.extend_from_slice(&scratch[..n]);
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(err) => return Err(err),
            }
        }
        Ok(None)
    }
}
pub struct Server {
    listener: UnixListener,
    peers: Vec<Peer>,
    dir: Directory,
    more: bool,
}
fn configure_shell(
    cmd: &mut Command,
    shell: &Path,
    dir: &Path,
    nonce: &str,
    lookup: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Option<()> {
    if shell.as_os_str().as_encoded_bytes().ends_with(b"/") {
        return None;
    }
    match shell.file_name()?.to_str()?.trim_start_matches('-') {
        "bash" => {
            cmd.arg("--rcfile").arg(dir.join("bashrc"));
        }
        "zsh" => {
            if let Some(zd) = lookup("ZDOTDIR") {
                cmd.env("CMEDIT_ORIG_ZDOTDIR", zd);
            }
            cmd.env("ZDOTDIR", dir.join("zsh"));
        }
        "fish" => {
            let data = lookup("XDG_DATA_DIRS")
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    cmd.env("CMEDIT_FISH_XDG_UNSET", "1");
                    "/usr/local/share:/usr/share".into()
                });
            let ours = dir.join("fish");
            let paths =
                env::join_paths(std::iter::once(ours.clone()).chain(env::split_paths(&data)))
                    .ok()?;
            cmd.env("CMEDIT_FISH_XDG", ours).env("XDG_DATA_DIRS", paths);
        }
        _ => return None,
    }
    cmd.env("CMEDIT_NONCE", nonce).env("CMEDIT_TERM", "1");
    Some(())
}
fn listen(path: &Path) -> io::Result<UnixListener> {
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}
fn editor_command(exe: &str) -> String {
    if !exe.is_empty()
        && exe
            .chars()
            .all(|c| c.is_alphanumeric() || "/._-+,@%=".contains(c))
    {
        format!("{exe} --wait")
    } else {
        format!("'{}' --wait", exe.replace('\'', "'\\''"))
    }
}
impl Server {
    pub fn open(cache: Option<PathBuf>) -> io::Result<Self> {
        let dir = env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|base| private(base, false).is_ok())
            .or_else(|| cache.filter(|base| private(base, true).is_ok()))
            .ok_or_else(|| io::Error::other("No private runtime directory"))?;
        let dir = Directory::create(&dir)?;
        let path = dir.0.join("ctl");
        let listener = listen(&path)?;
        Ok(Self {
            listener,
            dir,
            peers: vec![],
            more: false,
        })
    }
    pub fn integration(&self, cmd: &mut Command, shell: &Path) -> Option<String> {
        let nonce = random(16).ok()?;
        configure_shell(cmd, shell, &self.dir.0, &nonce, |key| env::var_os(key))?;
        Some(nonce)
    }
    pub fn configure(&self, cmd: &mut Command) {
        let path = env::var_os("PATH").unwrap_or_else(|| "/bin:/usr/bin".into());
        if let Ok(paths) =
            env::join_paths(std::iter::once(self.dir.0.clone()).chain(env::split_paths(&path)))
        {
            let editor = editor_command("cmedit");
            cmd.env("PATH", paths)
                .env("CMEDIT_SOCKET", self.dir.0.join("ctl"))
                .env("VISUAL", &editor)
                .env("EDITOR", editor);
        }
    }
    pub fn pending(&self) -> bool {
        self.more
    }
    pub fn sweep(&mut self, exists: impl Fn(u64) -> bool) -> bool {
        let mut closed = false;
        self.peers.retain_mut(|p|{
            if let Some(id)=p.wait{
                if !exists(id){
                    closed=true;
                    p.reply(CLOSED,"");
                    return false
                }
                // A disconnected --wait client should not occupy a slot.
                return matches!(p.stream.read(&mut [0]),Err(err) if matches!(err.kind(),io::ErrorKind::WouldBlock|io::ErrorKind::Interrupted))
            }
            p.since.elapsed()<TIMEOUT
        });
        closed && !self.peers.iter().any(|p| p.wait.is_some())
    }
    pub fn receive(&mut self) -> Option<(usize, Request)> {
        for _ in 0..128 {
            let Ok((stream, _)) = self.listener.accept() else {
                break;
            };
            if self.peers.len() < MAX_CLIENTS && stream.set_nonblocking(true).is_ok() {
                self.peers.push(Peer {
                    stream,
                    since: Instant::now(),
                    data: vec![],
                    wait: None,
                });
            }
        }
        let mut total = self.peers.iter().map(|p| p.data.len()).sum::<usize>();
        let mut budget = BATCH;
        let mut i = 0;
        self.more = false;
        while i < self.peers.len() {
            let peer = &mut self.peers[i];
            if peer.wait.is_some() {
                i += 1;
                continue;
            }
            total -= peer.data.len();
            let old = budget;
            let result = peer.receive(&mut budget);
            self.more |= old != budget;
            if total + peer.data.len() > MAX_PENDING {
                peer.reply(ERROR, "Too many pending bytes");
                self.peers.swap_remove(i);
                continue;
            }
            match result {
                Ok(Some(req)) => {
                    peer.data = Vec::new();
                    self.more = true;
                    return Some((i, req));
                }
                Ok(None) => {
                    total += peer.data.len();
                    i += 1
                }
                Err(err) => {
                    peer.reply(ERROR, &err.to_string());
                    self.peers.swap_remove(i);
                }
            }
            if budget == 0 {
                break;
            }
        }
        None
    }
    pub fn respond(&mut self, i: usize, reply: Result<Option<u64>, String>) {
        let peer = &mut self.peers[i];
        match reply {
            Ok(id) => {
                if peer.reply(OK, "") && id.is_some() {
                    peer.wait = id;
                    return;
                }
            }
            Err(e) => {
                peer.reply(ERROR, &e);
            }
        }
        self.peers.swap_remove(i);
    }
}

fn response(s: &mut UnixStream, tag: u8) -> Result<(), String> {
    let mut header = [0; HEADER];
    s.read_exact(&mut header)
        .map_err(|_| "The editor disconnected")?;
    let n = control::frame_len(&header)?;
    if n > control::MAX_NAME + HEADER + 4 {
        return Err("Invalid response".into());
    }
    let mut data = header.to_vec();
    data.resize(n, 0);
    s.read_exact(&mut data[HEADER..])
        .map_err(|e| e.to_string())?;
    control::check_response(&data, tag)
}
fn content(item: Item) -> Result<Content, String> {
    match item {
        Item::Stdin => {
            let mut data = Vec::new();
            io::stdin()
                .take(MAX_TEXT as u64 + 1)
                .read_to_end(&mut data)
                .map_err(|e| e.to_string())?;
            if data.len() > MAX_TEXT {
                eprintln!("cmedit: only the first 16 MiB of stdin will be shown");
                data.truncate(MAX_TEXT)
            }
            let mut text = String::from_utf8_lossy(&data).into_owned();
            text.truncate(text.floor_char_boundary(MAX_TEXT));
            Ok(Content::Text(String::new(), text))
        }
        Item::File(path, mut line) => {
            let mut p = Path::new(&path);
            if !p.exists()
                && let Some((name, n, _)) = control::line_suffix(&path)
                && Path::new(name).is_file()
            {
                p = Path::new(name);
                line = Some(n)
            }
            if p.is_dir() {
                return Err(format!("{} is a directory", p.display()));
            }
            Ok(Content::Open(
                std::path::absolute(p).map_err(|e| e.to_string())?,
                line,
            ))
        }
    }
}
pub fn client() -> Result<bool, String> {
    let Some(addr) = env::var_os("CMEDIT_SOCKET") else {
        return Ok(false);
    };
    let Some(args) = env::args_os()
        .skip(1)
        .map(|a| a.into_string().ok())
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(false);
    };
    let Some((wait, items)) = control::client_args(args.into_iter()) else {
        return Ok(false);
    };
    let mut waiting = Vec::new();
    for (i, item) in items.into_iter().enumerate() {
        let mut stream = match UnixStream::connect(Path::new(&addr)) {
            Ok(stream) => stream,
            Err(_) if i == 0 => return Ok(false),
            Err(err) => return Err(err.to_string()),
        };
        stream
            .set_read_timeout(Some(TIMEOUT))
            .map_err(|e| e.to_string())?;
        stream
            .set_write_timeout(Some(TIMEOUT))
            .map_err(|e| e.to_string())?;
        let req = Request {
            content: content(item)?,
            wait,
        }
        .encode()?;
        stream.write_all(&req).map_err(|e| e.to_string())?;
        response(&mut stream, OK)?;
        if wait {
            stream.set_read_timeout(None).map_err(|e| e.to_string())?;
            waiting.push(stream)
        }
    }
    for mut stream in waiting {
        response(&mut stream, CLOSED)?
    }
    Ok(true)
}

#[cfg(all(test, target_os = "linux"))]
#[path = "../../tests/original/shell.rs"]
pub(crate) mod original_shell;
