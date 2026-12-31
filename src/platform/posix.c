/* POSIX ABI boundary. Keep platform-specific termios and signal layouts here. */
#define _GNU_SOURCE
#define _POSIX_C_SOURCE 200809L
#include <errno.h>
#include <poll.h>
#include <signal.h>
#include <stdatomic.h>
#include <sched.h>
#include <stddef.h>
#include <sys/ioctl.h>
#include <termios.h>
#include <unistd.h>
#include <sys/resource.h>

#if defined(__linux__) && defined(__GLIBC__)
#include <malloc.h>
#include <stdlib.h>
#include <string.h>
#endif

#if defined(__linux__) && defined(__GLIBC__) && defined(M_ARENA_MAX) && defined(RLIMIT_AS)
static int arena_tuned(const char *tuning) {
    return getenv("MALLOC_ARENA_MAX") || getenv("MALLOC_ARENA_TEST") ||
           (tuning && (strstr(tuning, "glibc.malloc.arena_max=") ||
                       strstr(tuning, "glibc.malloc.arena_test=")));
}

/* Freeing a large mapping can raise both glibc thresholds. The next scan
 * then goes into a worker heap whose free tail can stay resident even
 * after malloc_trim. Keep the initial mapping threshold for the session.
 * These four options also disable glibc's dynamic adjustment themselves. */
static int fixed_mapping_threshold(const char *tuning) {
    if (getenv("MALLOC_MMAP_THRESHOLD_") || getenv("MALLOC_TRIM_THRESHOLD_") ||
        getenv("MALLOC_TOP_PAD_") || getenv("MALLOC_MMAP_MAX_") ||
        (tuning && (strstr(tuning, "glibc.malloc.mmap_threshold=") ||
                    strstr(tuning, "glibc.malloc.trim_threshold=") ||
                    strstr(tuning, "glibc.malloc.top_pad=") ||
                    strstr(tuning, "glibc.malloc.mmap_max="))))
        return 0;
    return mallopt(M_MMAP_THRESHOLD, 128 * 1024);
}

/* Separate arenas can reserve more address space than a small VM grants
 * the entire process. This also affects conversions and control clients. */
void cm_startup_memory(void) {
    struct rlimit r;
    if (getrlimit(RLIMIT_AS, &r) != 0 || r.rlim_cur > (rlim_t)256 * 1024 * 1024)
        return;
    const char *tuning = getenv("GLIBC_TUNABLES");
    if (arena_tuned(tuning))
        return;
    (void)mallopt(M_ARENA_MAX, 1);
    fixed_mapping_threshold(tuning);
}

/* With more address space, keep parallel arenas. Only interactive
 * sessions repeatedly load and discard documents in worker heaps. */
void cm_display_memory(void) {
    struct rlimit r;
    if (getrlimit(RLIMIT_AS, &r) != 0 || r.rlim_cur <= (rlim_t)256 * 1024 * 1024)
        return;
    const char *tuning = getenv("GLIBC_TUNABLES");
    if (arena_tuned(tuning) || !fixed_mapping_threshold(tuning))
        return;
#ifdef M_MXFAST
    /* On 64-bit glibc the 112-byte chunks for rope nodes can keep
     * adjacent text leaves apart until after the worker heap's trim
     * opportunity. Keep fastbins for smaller objects. Set this before
     * starting workers, and defer to explicit malloc tuning. */
    if (sizeof(size_t) == 8 && !(tuning && strstr(tuning, "glibc.malloc.")))
        (void)mallopt(M_MXFAST, 96);
#endif
}
#else
void cm_startup_memory(void) {}
void cm_display_memory(void) {}
#endif

#if defined(__linux__)
unsigned long long cm_address_limit(void) {
    struct rlimit r;
    if (getrlimit(RLIMIT_AS, &r) || r.rlim_cur == RLIM_INFINITY)
        return 0;
    return r.rlim_cur;
}
#endif

long cm_proc_clock_ticks(void) { return sysconf(_SC_CLK_TCK); }

static struct termios original;
static volatile sig_atomic_t stopping;
static const int signals[] = {SIGHUP, SIGINT, SIGQUIT, SIGTERM, SIGWINCH};
static struct sigaction previous[sizeof signals / sizeof signals[0]];
static size_t installed;

/* The signal can arrive on a worker or just before poll. A byte on the
 * existing nonblocking completion socket survives both races. A full
 * socket already has a pending wakeup. Read geometry in the driver only.
 * On a platform without lock-free atomic ints retain the timed fallback. */
#if ATOMIC_INT_LOCK_FREE == 2
static atomic_int notify_fd = -1;
static atomic_uint notifying = 0;
#endif
static void notify(int sig) {
    int saved = errno;
    if (sig != SIGWINCH) stopping = sig;
#if ATOMIC_INT_LOCK_FREE == 2
    atomic_fetch_add(&notifying, 1);
    int fd = atomic_load(&notify_fd);
    if (fd >= 0) {
        unsigned char byte = 1;
        ssize_t sent = write(fd, &byte, 1);
        (void)sent;
    }
    atomic_fetch_sub(&notifying, 1);
#endif
    errno = saved;
}

static void restore_handlers(void) {
    int saved = errno;
#if ATOMIC_INT_LOCK_FREE == 2
    /* Do not let an in-flight handler write through a reused descriptor
     * after the owner drops the socket. No new writer can acquire it. */
    atomic_store(&notify_fd, -1);
#endif
    while (installed) {
        --installed;
        sigaction(signals[installed], &previous[installed], NULL);
    }
#if ATOMIC_INT_LOCK_FREE == 2
    while (atomic_load(&notifying)) sched_yield();
#endif
    errno = saved;
}

int cm_raw(int wake) {
    if (tcgetattr(STDIN_FILENO, &original) < 0) return -1;
    struct termios t = original;
    t.c_iflag &= ~(IGNBRK | BRKINT | PARMRK | ISTRIP | INLCR | IGNCR | ICRNL | IXON);
    t.c_oflag &= ~OPOST;
    t.c_lflag &= ~(ECHO | ECHONL | ICANON | ISIG | IEXTEN);
    t.c_cflag = (t.c_cflag & ~(CSIZE | PARENB)) | CS8;
    t.c_cc[VMIN] = 1;
    t.c_cc[VTIME] = 0;
    struct sigaction sa = {0};
    sa.sa_handler = notify;
    sigemptyset(&sa.sa_mask);
    stopping = 0;
#if ATOMIC_INT_LOCK_FREE == 2
    atomic_store(&notify_fd, wake);
#else
    (void)wake;
#endif
    for (; installed < sizeof signals / sizeof signals[0]; ++installed) {
        sa.sa_flags = signals[installed] == SIGWINCH ? SA_RESTART : 0;
        if (sigaction(signals[installed], &sa, &previous[installed]) < 0) {
            restore_handlers();
            return -1;
        }
    }
    if (tcsetattr(STDIN_FILENO, TCSANOW, &t) < 0) {
        restore_handlers();
        return -1;
    }
    return 0;
}

void cm_restore(void) {
    while (tcsetattr(STDIN_FILENO, TCSANOW, &original) < 0 && errno == EINTR) {}
    restore_handlers();
}

int cm_size(int *rows, int *cols, int *width, int *height) {
    struct winsize size = {0};
    if (ioctl(STDOUT_FILENO, TIOCGWINSZ, &size) < 0) return -1;
    *rows = size.ws_row;
    *cols = size.ws_col;
    *width = size.ws_xpixel;
    *height = size.ws_ypixel;
    return 0;
}

/* Returns -2 on hangup or a termination signal, 0 on timeout, -1 on error. */
int cm_read(unsigned char *bytes, int len, int timeout_ms) {
    struct pollfd p = {STDIN_FILENO, POLLIN, 0};
    if (stopping) return -2;
    int ready = poll(&p, 1, timeout_ms);
    if (stopping) return -2;
    if (ready < 0) return errno == EINTR ? 0 : -1;
    if (!ready) return 0;
    ssize_t n = read(STDIN_FILENO, bytes, len);
    if (n < 0 && errno == EINTR) return 0;
    return n == 0 ? -2 : (int)n;
}

#include <fcntl.h>

/* Preview workers must not block if a file is replaced by a FIFO. */
int cm_preview_flags(void) { return O_NONBLOCK | O_NOCTTY | O_NOFOLLOW; }
int cm_pipe_flags(void) { return O_NONBLOCK | O_NOCTTY; }

int cm_nonblocking(int fd) {
    int flags = fcntl(fd, F_GETFL);
    return flags < 0 ? -1 : fcntl(fd, F_SETFL, flags | O_NONBLOCK);
}

#include <stdio.h>
/* The destination must still be absent at the instant a move commits. */
int cm_rename_new(const char *from, const char *to) {
#if defined(__linux__) && defined(RENAME_NOREPLACE)
    return renameat2(AT_FDCWD, from, AT_FDCWD, to, RENAME_NOREPLACE);
#elif defined(__APPLE__) && defined(RENAME_EXCL)
    return renamex_np(from, to, RENAME_EXCL);
#else
    (void)from; (void)to;
    errno = ENOTSUP;
    return -1;
#endif
}

/* Pseudo-terminal support. The master belongs to the driver and is always
 * nonblocking. The slave becomes the interactive program's controlling tty. */
#include <stdlib.h>
#include <string.h>
int cm_pty_size(int master, int rows, int cols, int cw, int ch) {
    struct winsize w = {0};
    w.ws_row = (unsigned short)rows;
    w.ws_col = (unsigned short)cols;
    w.ws_xpixel = (unsigned short)(cw * cols > 65535 ? 0 : cw * cols);
    w.ws_ypixel = (unsigned short)(ch * rows > 65535 ? 0 : ch * rows);
    return ioctl(master, TIOCSWINSZ, &w);
}
int cm_pty_open(int *slave) {
    int master = posix_openpt(O_RDWR | O_NOCTTY | O_CLOEXEC | O_NONBLOCK);
    if (master < 0) return -1;
    if (grantpt(master) || unlockpt(master)) goto fail;
#ifdef __linux__
    char path[256];
    int err = ptsname_r(master, path, sizeof path);
    if (err) { errno = err; goto fail; }
#else
    const char *path = ptsname(master);
    if (path == NULL) goto fail;
#endif
    *slave = open(path, O_RDWR | O_NOCTTY | O_CLOEXEC);
    if (*slave < 0) goto fail;
    if (installed && tcsetattr(*slave, TCSANOW, &original) < 0) {
        close(*slave);
        goto fail;
    }
    return master;
fail: {
    int saved = errno;
    close(master);
    errno = saved;
    return -1;
    }
}
/* Only async-signal-safe operations are used between fork and exec. */
int cm_pty_session(void) {
    if (setsid() < 0 || ioctl(STDIN_FILENO, TIOCSCTTY, 0) < 0) return -1;
    struct sigaction a = {0};
    a.sa_handler = SIG_DFL;
    sigemptyset(&a.sa_mask);
    const int reset[] = {SIGHUP,SIGINT,SIGQUIT,SIGTERM,SIGWINCH,SIGTSTP,SIGTTIN,SIGTTOU,SIGPIPE};
    for (unsigned i=0; i<sizeof reset/sizeof reset[0]; i++)
        if (sigaction(reset[i], &a, NULL) < 0) return -1;
    return sigprocmask(SIG_SETMASK, &a.sa_mask, NULL);
}
int cm_pty_fg(int fd) {return tcgetpgrp(fd);}
/* A cached group is eligible only while its leader belongs to this shell
 * session. A live foreground pipeline may already have lost its leader. */
int cm_pty_signal(int master, int shell, int group, int action) {
    const int values[] = {SIGINT,SIGTERM,SIGKILL,SIGSTOP,SIGCONT,SIGHUP};
    if (action < 0 || action >= (int)(sizeof values / sizeof values[0])
        || group <= 1 || shell <= 1 || group == getpgrp()
        || (group == shell && action != 0 && action != 5 && action != 2)) {
        errno = EINVAL; return -1;
    }
    if (group != tcgetpgrp(master) && getsid(group) != shell) {
        errno = ESRCH; return -1;
    }
    return kill(-group, values[action]);
}
/* Return 1 for terminal input (including signals), 2 for child readiness,
 * or 0 only after an actual timeout. */
int cm_pty_wait(const int *masters, const int *writing, int n, int timeout_ms) {
    /* stdin, up to nine PTYs and one optional completion socket. */
    struct pollfd streams[11];
    if (n < 0 || n > 10) {errno=EINVAL;return -1;}
    streams[0] = (struct pollfd){STDIN_FILENO,POLLIN,0};
    for (int i=0; i<n; i++)
        streams[i+1]=(struct pollfd){masters[i],POLLIN | (writing[i]?POLLOUT:0),0};
    if (stopping) return 1;
    int ready=poll(streams, (nfds_t)n+1, timeout_ms);
    if (stopping || (ready<0 && errno==EINTR)) return 1;
    if (ready<=0) return ready;
    return streams[0].revents ? 1 : 2;
}

#include <time.h>
int cm_local_parts(unsigned long long seconds, int *parts) {
    time_t t = (time_t)seconds;
    struct tm l;
    if (t < 0 || !localtime_r(&t,&l)) return 0;
    parts[0] = l.tm_year + 1900;
    parts[1] = l.tm_mon + 1;
    parts[2] = l.tm_mday;
    parts[3] = l.tm_hour;
    parts[4] = l.tm_min;
    return 1;
}

/* Only for the automatic git status reader. Called after fork, before
 * exec, with no allocation. Respect an existing stricter resource limit. */
int cm_status_limit(void) {
#ifdef RLIMIT_AS
    struct rlimit r;
    const rlim_t cap = (rlim_t)1024 * 1024 * 1024;
    if (getrlimit(RLIMIT_AS, &r) < 0) return -1;
    if (r.rlim_cur > cap) r.rlim_cur = cap;
    if (r.rlim_max > cap) r.rlim_max = cap;
    return setrlimit(RLIMIT_AS, &r);
#else
    return 0;
#endif
}
void cm_status_cancel(int group) {
    if (group > 1 && group != getpgrp()) (void)kill(-group, SIGKILL);
}
