//! One-shot backing stores for the outer terminal. Never accept a path
//! from a terminal reply, an image or a child process.
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::{
    collections::hash_map::RandomState,
    fs::{self, OpenOptions},
    hash::BuildHasher,
    io::{self, Write},
    path::PathBuf,
};

pub(crate) struct Object {
    path: PathBuf,
    #[cfg(unix)]
    identity: (u64, u64),
    pub name: String,
    pub size: usize,
}

impl Object {
    // On Linux a regular file in /dev/shm is the POSIX shm object. A
    // write, unlike a fault into an mmap, can recover cleanly from ENOSPC.
    // Other platforms use Kitty's delete-after-reading file transport.
    pub const KIND: char = if cfg!(target_os = "linux") { 's' } else { 't' };

    pub fn store(pixels: &[u8]) -> io::Result<Self> {
        let pid = std::process::id();
        let nonce = RandomState::new().hash_one(pid);
        let (path, name) = if Self::KIND == 's' {
            let leaf = format!("cm-{pid}-{nonce:016x}");
            (PathBuf::from("/dev/shm").join(&leaf), format!("/{leaf}"))
        } else {
            let path = std::env::temp_dir().join(format!(
                "cmedit-tty-graphics-protocol-{pid}-{nonce:016x}.bin"
            ));
            let name = path
                .to_str()
                .filter(|s| path.is_absolute() && s.len() <= 3072)
                .ok_or_else(|| io::Error::other("Cannot encode temporary graphics path"))?
                .to_owned();
            (path, name)
        };
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&path)?;
        #[cfg(unix)]
        let identity = match file.metadata() {
            Ok(m) => super::file_identity(&m),
            Err(err) => {
                let _ = fs::remove_file(&path);
                return Err(err);
            }
        };
        let object = Object {
            path,
            name,
            #[cfg(unix)]
            identity,
            size: pixels.len(),
        };
        let result = file.write_all(pixels);
        drop(file);
        result?;
        Ok(object)
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        // A working terminal has usually already unlinked it. Avoid
        // touching a replacement if the old name is reused.
        #[cfg(unix)]
        if !fs::symlink_metadata(&self.path)
            .is_ok_and(|m| super::file_identity(&m) == self.identity)
        {
            return;
        }
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn private_shm_bytes_and_automatic_cleanup() {
    use std::os::unix::fs::MetadataExt;
    let pixels = [15, 16, 17, 255].repeat(1024 * 1024);
    let Ok(obj) = Object::store(&pixels) else {
        // Shared memory is optional in a sandbox.
        return;
    };
    assert!(
        obj.name
            .starts_with(&format!("/cm-{}-", std::process::id()))
    );
    assert!(!obj.name[1..].contains('/'));
    let path = obj.path.clone();
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o077, 0);
    assert_eq!(fs::read(&path).unwrap(), pixels);
    drop(obj);
    assert!(!path.exists());
}
