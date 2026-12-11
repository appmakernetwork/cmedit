/*
 * cmedit_term.c - tiny C helpers that are awkward to express through the
 * Haskell `unix` package alone: TIOCGWINSZ ioctls for terminal size, POSIX
 * shared-memory helpers for kitty graphics t=s transport, pseudo-terminal
 * spawning/control, and Unix domain control sockets.
 */
#define _GNU_SOURCE
/* 64-bit file offsets on a 32-bit build too: open() then takes files past
 * 2 GB (O_LARGEFILE), and read/write never hit EOVERFLOW there. Must come
 * before the first #include. */
#define _FILE_OFFSET_BITS 64
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <signal.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <unistd.h>
#if defined(__linux__)
#include <sys/syscall.h>
#endif
#include <stdio.h>

#if defined(__linux__) && defined(__GLIBC__) && \
    (__GLIBC__ > 2 || (__GLIBC__ == 2 && __GLIBC_MINOR__ >= 34))
#define CMEDIT_HAS_CLOSE_RANGE 1
#endif

/*
 * Fill *rows and *cols with the current size of the terminal attached to fd.
 * Returns 0 on success, -1 on failure (in which case *rows/*cols are
 * untouched and the caller should fall back to a default or $LINES/$COLUMNS).
 */
int cmedit_get_winsize(int fd, int *rows, int *cols)
{
    struct winsize ws;
    if (ioctl(fd, TIOCGWINSZ, &ws) == -1) {
        return -1;
    }
    if (ws.ws_row == 0 || ws.ws_col == 0) {
        return -1;
    }
    *rows = ws.ws_row;
    *cols = ws.ws_col;
    return 0;
}

/*
 * Fill *xpx and *ypx with the terminal's total text-area size in pixels, if
 * the kernel knows it. Many terminals leave ws_xpixel/ws_ypixel zero; this
 * returns -1 then and the caller falls back to the XTWINOPS 14/16 queries.
 */
int cmedit_get_winsize_px(int fd, int *xpx, int *ypx)
{
    struct winsize ws;
    if (ioctl(fd, TIOCGWINSZ, &ws) == -1) {
        return -1;
    }
    if (ws.ws_xpixel == 0 || ws.ws_ypixel == 0) {
        return -1;
    }
    *xpx = ws.ws_xpixel;
    *ypx = ws.ws_ypixel;
    return 0;
}

/*
 * Create a fresh owner-only (0600) POSIX shared-memory object with O_EXCL,
 * fill it with len bytes from data, and close the fd.
 *
 * Returns:
 *   0  on success
 *   1  if an object with that name already existed (EEXIST: caller may retry)
 *  -1  on any other error (any created object is unlinked before returning)
 */
int cmedit_shm_write(const char *name, const unsigned char *data, size_t len)
{
    int fd = shm_open(name, O_CREAT | O_EXCL | O_RDWR, 0600);
    if (fd < 0) {
        return (errno == EEXIST) ? 1 : -1;
    }
#ifdef __APPLE__
    /* macOS shm_open fds reject write(2); populate via ftruncate + mmap. */
    if (len > 0) {
        if (ftruncate(fd, (off_t)len) < 0) {
            close(fd);
            shm_unlink(name);
            return -1;
        }
        void *mem = mmap(NULL, len, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
        if (mem == MAP_FAILED) {
            close(fd);
            shm_unlink(name);
            return -1;
        }
        memcpy(mem, data, len);
        munmap(mem, len);
    }
#else
    /* write(2) returns ENOSPC cleanly if /dev/shm is full (no SIGBUS). */
    size_t off = 0;
    while (off < len) {
        ssize_t n = write(fd, data + off, len - off);
        if (n < 0) {
            if (errno == EINTR) {
                continue;
            }
            close(fd);
            shm_unlink(name);
            return -1;
        }
        if (n == 0) {
            close(fd);
            shm_unlink(name);
            return -1;
        }
        off += (size_t)n;
    }
#endif
    if (close(fd) < 0) {
        shm_unlink(name);
        return -1;
    }
    return 0;
}

/*
 * Unlink a POSIX shared-memory object by name (best-effort; ENOENT is normal
 * once the terminal has already consumed it).
 */
int cmedit_shm_unlink(const char *name)
{
    return shm_unlink(name);
}

/* --------------------------------------------------------------------------
 * Pseudo-terminal helpers
 * -------------------------------------------------------------------------- */

static unsigned short clamp_dim(int d)
{
    if (d < 1) {
        return 1;
    }
    if (d > 65535) {
        return 65535;
    }
    return (unsigned short)d;
}

static void write_all_best_effort(int fd, const char *s)
{
    size_t len = 0;
    while (s[len] != '\0') {
        len++;
    }
    size_t off = 0;
    while (off < len) {
        ssize_t n = write(fd, s + off, len - off);
        if (n < 0) {
            if (errno == EINTR) {
                continue;
            }
            break;
        }
        if (n == 0) {
            break;
        }
        off += (size_t)n;
    }
}

/*
 * Spawn a child process attached to a fresh pseudo-terminal.
 * All preparation (argv, envp, slave path, winsize, signal structs, fd limit)
 * is done before fork() so the child executes strictly async-signal-safe calls.
 *
 * Returns 0 on success (*out_master_fd and *out_child_pid populated, master fd
 * configured with O_NONBLOCK and FD_CLOEXEC), or a positive errno on failure.
 */
int cmedit_pty_spawn(
    const char *prog,
    char *const argv[],
    char *const envp[],
    const char *cwd,
    int rows,
    int cols,
    int *out_master_fd,
    int *out_child_pid)
{
    int master = posix_openpt(O_RDWR | O_NOCTTY);
    if (master < 0) {
        return (errno != 0) ? errno : EIO;
    }
    if (fcntl(master, F_SETFD, FD_CLOEXEC) < 0) {
        int e = errno;
        close(master);
        return (e != 0) ? e : EIO;
    }
    if (grantpt(master) != 0 || unlockpt(master) != 0) {
        int e = errno;
        close(master);
        return (e != 0) ? e : EIO;
    }

    char slave_path[256];
#ifdef __APPLE__
    if (ioctl(master, TIOCPTYGNAME, slave_path) != 0) {
        int e = errno;
        close(master);
        return (e != 0) ? e : EIO;
    }
#else
    if (ptsname_r(master, slave_path, sizeof(slave_path)) != 0) {
        int e = errno;
        close(master);
        return (e != 0) ? e : EIO;
    }
#endif

    struct winsize ws;
    memset(&ws, 0, sizeof(ws));
    ws.ws_row = clamp_dim(rows);
    ws.ws_col = clamp_dim(cols);
    (void)ioctl(master, TIOCSWINSZ, &ws);

    long max_fd = sysconf(_SC_OPEN_MAX);
    if (max_fd < 0 || max_fd > 65536) {
        max_fd = 65536;
    }

    sigset_t empty_mask;
    sigemptyset(&empty_mask);
    struct sigaction sa_dfl;
    memset(&sa_dfl, 0, sizeof(sa_dfl));
    sa_dfl.sa_handler = SIG_DFL;
    sigemptyset(&sa_dfl.sa_mask);

    pid_t pid = fork();
    if (pid < 0) {
        int e = errno;
        close(master);
        return (e != 0) ? e : EAGAIN;
    }

    if (pid == 0) {
        /* Child: strictly async-signal-safe calls only. */
        int sig_limit = 64;
#ifdef NSIG
        if (NSIG > 1) {
            sig_limit = NSIG;
        }
#endif
        for (int s = 1; s < sig_limit; s++) {
            (void)sigaction(s, &sa_dfl, NULL);
        }
        (void)sigprocmask(SIG_SETMASK, &empty_mask, NULL);

        if (setsid() < 0) {
            _exit(127);
        }

        int slave;
        do {
            slave = open(slave_path, O_RDWR);
        } while (slave < 0 && errno == EINTR);
        if (slave < 0) {
            _exit(127);
        }

        (void)ioctl(slave, TIOCSCTTY, 0);

        for (int target = 0; target <= 2; target++) {
            if (slave != target) {
                int dr;
                do {
                    dr = dup2(slave, target);
                } while (dr < 0 && errno == EINTR);
                if (dr < 0) {
                    _exit(127);
                }
            }
        }

#ifdef CMEDIT_HAS_CLOSE_RANGE
        if (close_range(3, ~0U, 0) != 0)
#endif
        {
            for (int fd = 3; fd < (int)max_fd; fd++) {
                (void)close(fd);
            }
        }

        if (cwd != NULL && cwd[0] != '\0') {
            (void)chdir(cwd);
        }

        execve(prog, argv, envp);

        write_all_best_effort(2, "cmedit: exec failed: ");
        write_all_best_effort(2, prog);
        write_all_best_effort(2, "\r\n");
        _exit(127);
    }

    /* Parent */
    int flags = fcntl(master, F_GETFL, 0);
    if (flags >= 0) {
        (void)fcntl(master, F_SETFL, flags | O_NONBLOCK);
    }

    *out_master_fd = master;
    *out_child_pid = (int)pid;
    return 0;
}

/*
 * Non-blocking read of up to len bytes from master_fd.
 * Returns:
 *   > 0  bytes read
 *    0   EOF
 *   -2   EAGAIN / EWOULDBLOCK
 *   -1   EIO (Linux slave closed) or other error
 */
ssize_t cmedit_pty_read(int master_fd, unsigned char *buf, size_t len)
{
    ssize_t n;
    do {
        n = read(master_fd, buf, len);
    } while (n < 0 && errno == EINTR);
    if (n >= 0) {
        return n;
    }
    if (errno == EAGAIN || errno == EWOULDBLOCK) {
        return -2;
    }
    return -1;
}

/*
 * Non-blocking write of up to len bytes to master_fd.
 * Returns:
 *   >= 0  bytes written
 *    -2   EAGAIN / EWOULDBLOCK
 *    -1   error
 */
ssize_t cmedit_pty_write(int master_fd, const unsigned char *buf, size_t len)
{
    ssize_t n;
    do {
        n = write(master_fd, buf, len);
    } while (n < 0 && errno == EINTR);
    if (n >= 0) {
        return n;
    }
    if (errno == EAGAIN || errno == EWOULDBLOCK) {
        return -2;
    }
    return -1;
}

int cmedit_pty_resize(int master_fd, int rows, int cols, int xpx, int ypx)
{
    struct winsize ws;
    memset(&ws, 0, sizeof(ws));
    ws.ws_row = clamp_dim(rows);
    ws.ws_col = clamp_dim(cols);
    /* the grid in pixels when the real terminal said (programs that draw
       pictures size them from it); 0 when unknown */
    ws.ws_xpixel = (xpx > 0 && xpx <= 65535) ? xpx : 0;
    ws.ws_ypixel = (ypx > 0 && ypx <= 65535) ? ypx : 0;
    return ioctl(master_fd, TIOCSWINSZ, &ws);
}

int cmedit_pty_foreground(int master_fd)
{
    pid_t pg = tcgetpgrp(master_fd);
    if (pg <= 0) {
        return -1;
    }
    return (int)pg;
}

static int map_pty_signal(int sig_idx)
{
    switch (sig_idx) {
        case 0: return SIGINT;
        case 1: return SIGQUIT;
        case 2: return SIGTERM;
        case 3: return SIGKILL;
        case 4: return SIGSTOP;
        case 5: return SIGCONT;
        case 6: return SIGHUP;
        default: return -1;
    }
}

/*
 * Send a PtySignal (encoded 0..6) to pgid via killpg, falling back to
 * killpg/kill on fallback_pid.
 */
int cmedit_pty_signal(int pgid, int fallback_pid, int sig_idx)
{
    int sig = map_pty_signal(sig_idx);
    if (sig < 0) {
        return -1;
    }
    if (pgid > 0) {
        if (killpg((pid_t)pgid, sig) == 0) {
            return 0;
        }
    }
    if (fallback_pid > 0) {
        if (killpg((pid_t)fallback_pid, sig) == 0) {
            return 0;
        }
        return kill((pid_t)fallback_pid, sig);
    }
    return -1;
}

/*
 * Send a signal directly to a process group (and optionally the pid itself).
 */
int cmedit_killpg(int pgid, int sig_idx)
{
    int sig = map_pty_signal(sig_idx);
    if (sig < 0 || pgid <= 0) {
        return -1;
    }
    int r = killpg((pid_t)pgid, sig);
    if (r < 0 && errno == ESRCH) {
        r = kill((pid_t)pgid, sig);
    }
    return r;
}

/*
 * Return 1 if process group pgid (or pid pgid) still exists, 0 otherwise.
 */
int cmedit_pgid_alive(int pgid)
{
    if (pgid <= 0) {
        return 0;
    }
    if (killpg((pid_t)pgid, 0) == 0 || errno == EPERM) {
        return 1;
    }
    if (kill((pid_t)pgid, 0) == 0 || errno == EPERM) {
        return 1;
    }
    return 0;
}

/*
 * Non-blocking waitpid on child_pid.
 * Returns:
 *   >= 0  exit status (WEXITSTATUS, or 128 + WTERMSIG)
 *   -1    still running
 *   -2    waitpid error (e.g. ECHILD)
 */
int cmedit_pty_reap(int child_pid)
{
    int status = 0;
    pid_t r;
    do {
        r = waitpid((pid_t)child_pid, &status, WNOHANG);
    } while (r < 0 && errno == EINTR);
    if (r == 0) {
        return -1;
    }
    if (r < 0) {
        return -2;
    }
    if (WIFEXITED(status)) {
        return WEXITSTATUS(status);
    }
    if (WIFSIGNALED(status)) {
        return 128 + WTERMSIG(status);
    }
    return 0;
}

int cmedit_close_fd(int fd)
{
    int r;
    do {
        r = close(fd);
    } while (r < 0 && errno == EINTR);
    return r;
}

int cmedit_clock_ticks(void)
{
    long t = sysconf(_SC_CLK_TCK);
    return (t > 0) ? (int)t : 100;
}

/* --------------------------------------------------------------------------
 * Control socket (AF_UNIX, SOCK_STREAM)
 * -------------------------------------------------------------------------- */

/*
 * Create a listening AF_UNIX stream socket at path with mode 0600, O_NONBLOCK
 * and FD_CLOEXEC. If a socket file already exists at path, probe it with
 * connect(); only unlink it if connect() fails (stale socket).
 *
 * Returns >= 0 (listen fd) on success, or -1 on error (*out_err populated).
 */
int cmedit_ctl_listen(const char *path, int *out_err)
{
    struct sockaddr_un addr;
    size_t plen = strlen(path);
    if (plen == 0 || plen >= sizeof(addr.sun_path)) {
        *out_err = ENAMETOOLONG;
        return -1;
    }

    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    memcpy(addr.sun_path, path, plen + 1);

    struct stat st;
    if (lstat(path, &st) == 0) {
        if (!S_ISSOCK(st.st_mode)) {
            *out_err = EEXIST;
            return -1;
        }
        int probe = socket(AF_UNIX, SOCK_STREAM, 0);
        if (probe < 0) {
            *out_err = errno;
            return -1;
        }
        int pflags = fcntl(probe, F_GETFL, 0);
        if (pflags >= 0) {
            (void)fcntl(probe, F_SETFL, pflags | O_NONBLOCK);
        }
        int cr;
        do {
            cr = connect(probe, (struct sockaddr *)&addr, sizeof(addr));
        } while (cr < 0 && errno == EINTR);
        int ce = errno;
        close(probe);
        if (cr == 0 || ce == EAGAIN || ce == EINPROGRESS) {
            *out_err = EADDRINUSE;
            return -1;
        }
        if (unlink(path) < 0 && errno != ENOENT) {
            *out_err = errno;
            return -1;
        }
    }

    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) {
        *out_err = errno;
        return -1;
    }
    if (fcntl(fd, F_SETFD, FD_CLOEXEC) < 0) {
        int e = errno;
        close(fd);
        *out_err = e;
        return -1;
    }
    int flags = fcntl(fd, F_GETFL, 0);
    if (flags < 0 || fcntl(fd, F_SETFL, flags | O_NONBLOCK) < 0) {
        int e = errno;
        close(fd);
        *out_err = e;
        return -1;
    }

    if (bind(fd, (struct sockaddr *)&addr, sizeof(addr)) < 0) {
        int e = errno;
        close(fd);
        *out_err = e;
        return -1;
    }
    if (chmod(path, 0600) < 0) {
        int e = errno;
        unlink(path);
        close(fd);
        *out_err = e;
        return -1;
    }
    if (listen(fd, 16) < 0) {
        int e = errno;
        unlink(path);
        close(fd);
        *out_err = e;
        return -1;
    }

    *out_err = 0;
    return fd;
}

/*
 * Non-blocking accept on listen_fd.
 * Returns:
 *   >= 0  accepted client fd (with FD_CLOEXEC set)
 *   -2    EAGAIN / EWOULDBLOCK / ECONNABORTED / EPROTO (wait and retry)
 *   -1    fatal error (*out_err populated)
 */
int cmedit_ctl_accept(int listen_fd, int *out_err)
{
    int cfd;
    do {
        cfd = accept(listen_fd, NULL, NULL);
    } while (cfd < 0 && errno == EINTR);
    if (cfd < 0) {
        int e = errno;
        if (e == EAGAIN || e == EWOULDBLOCK || e == ECONNABORTED || e == EPROTO) {
            *out_err = e;
            return -2;
        }
        *out_err = e;
        return -1;
    }
    (void)fcntl(cfd, F_SETFD, FD_CLOEXEC);
    *out_err = 0;
    return cfd;
}

/*
 * Connect to a Unix domain stream socket at path.
 * Returns >= 0 (client fd with FD_CLOEXEC set) on success, or -1 (*out_err set).
 */
int cmedit_ctl_connect(const char *path, int *out_err)
{
    struct sockaddr_un addr;
    size_t plen = strlen(path);
    if (plen == 0 || plen >= sizeof(addr.sun_path)) {
        *out_err = ENAMETOOLONG;
        return -1;
    }
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    memcpy(addr.sun_path, path, plen + 1);

    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) {
        *out_err = errno;
        return -1;
    }
    (void)fcntl(fd, F_SETFD, FD_CLOEXEC);

    int r;
    do {
        r = connect(fd, (struct sockaddr *)&addr, sizeof(addr));
    } while (r < 0 && errno == EINTR);
    if (r < 0) {
        int e = errno;
        close(fd);
        *out_err = e;
        return -1;
    }
    *out_err = 0;
    return fd;
}

/*
 * File-system calls for moves, copies and deletes that may block for a long
 * time (plan 0050, "the freeze"): the Haskell side imports these (and
 * unlink/rmdir/rename/read/write/close) as `safe` calls, so a call that
 * sleeps in the kernel releases its capability and the rest of the program,
 * the garbage collector included, carries on.
 *
 * Open a regular file for reading. Opened non-blocking so a path swapped
 * for a FIFO cannot block the open, never through a final symbolic link,
 * close-on-exec so terminal-panel children do not inherit it. Returns the
 * fd, -1 with errno set, or -2 when the path is not a regular file.
 */
int cmedit_open_read(const char *path)
{
    int fd = open(path, O_RDONLY | O_NONBLOCK | O_NOFOLLOW | O_CLOEXEC);
    if (fd < 0) {
        return -1;
    }
    struct stat st;
    if (fstat(fd, &st) != 0) {
        int e = errno;
        close(fd);
        errno = e;
        return -1;
    }
    if (!S_ISREG(st.st_mode)) {
        close(fd);
        return -2;
    }
    int fl = fcntl(fd, F_GETFL);
    if (fl != -1) {
        (void)fcntl(fd, F_SETFL, fl & ~O_NONBLOCK);
    }
    return fd;
}

/*
 * Create a new file for writing: never an existing name (O_EXCL, which also
 * refuses a symbolic link there), mode 0666 less the umask, close-on-exec,
 * and no truncation. (GHC's WriteMode truncates even a brand-new file, and
 * on ext4 a truncated file is flushed when closed: close() then queues all
 * of its dirty pages for writing, and a later unlink waits for every one.)
 */
int cmedit_open_new(const char *path)
{
    return open(path, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0666);
}

/*
 * rename(2) that never replaces: fails with EEXIST when `to` exists, as an
 * atomic step where the kernel offers one (Linux renameat2 with
 * RENAME_NOREPLACE, macOS renamex_np with RENAME_EXCL). Where it does not
 * (an old kernel, or a file system that refuses the flag: EINVAL/ENOSYS/
 * ENOTSUP), it falls back to an lstat check and a plain rename, which
 * leaves the short race the atomic call closes. Called through a safe FFI
 * import: a rename can sleep on a slow disk.
 */
int cmedit_rename_noreplace(const char *from, const char *to)
{
#if defined(__linux__) && defined(SYS_renameat2)
    long r = syscall(SYS_renameat2, AT_FDCWD, from, AT_FDCWD, to, 1 /* RENAME_NOREPLACE */);
    if (r == 0)
        return 0;
    if (errno != EINVAL && errno != ENOSYS && errno != ENOTSUP && errno != EOPNOTSUPP)
        return -1;
#elif defined(__APPLE__) && defined(RENAME_EXCL)
    if (renamex_np(from, to, RENAME_EXCL) == 0)
        return 0;
    if (errno != EINVAL && errno != ENOTSUP)
        return -1;
#endif
    {
        struct stat st;
        if (lstat(to, &st) == 0) {
            errno = EEXIST;
            return -1;
        }
        if (errno != ENOENT)
            return -1;
    }
    return rename(from, to);
}
