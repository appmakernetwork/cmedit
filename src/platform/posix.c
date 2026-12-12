/* POSIX ABI boundary. Keep platform-specific termios and signal layouts here. */
#define _GNU_SOURCE
#define _POSIX_C_SOURCE 200809L
#include <errno.h>
#include <poll.h>
#include <signal.h>
#include <stddef.h>
#include <sys/ioctl.h>
#include <termios.h>
#include <unistd.h>

static struct termios original;
static volatile sig_atomic_t stopping;
static const int signals[] = {SIGHUP, SIGINT, SIGQUIT, SIGTERM};
static struct sigaction previous[sizeof signals / sizeof signals[0]];
static size_t installed;

static void stop(int sig) { stopping = sig; }

static void restore_handlers(void) {
    while (installed) {
        --installed;
        sigaction(signals[installed], &previous[installed], NULL);
    }
}

int cm_raw(void) {
    if (tcgetattr(STDIN_FILENO, &original) < 0) return -1;
    struct termios t = original;
    t.c_iflag &= ~(IGNBRK | BRKINT | PARMRK | ISTRIP | INLCR | IGNCR | ICRNL | IXON);
    t.c_oflag &= ~OPOST;
    t.c_lflag &= ~(ECHO | ECHONL | ICANON | ISIG | IEXTEN);
    t.c_cflag = (t.c_cflag & ~(CSIZE | PARENB)) | CS8;
    t.c_cc[VMIN] = 1;
    t.c_cc[VTIME] = 0;
    struct sigaction sa = {0};
    sa.sa_handler = stop;
    sigemptyset(&sa.sa_mask);
    stopping = 0;
    for (; installed < sizeof signals / sizeof signals[0]; ++installed) {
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

int cm_size(int *rows, int *cols) {
    struct winsize size = {0};
    if (ioctl(STDOUT_FILENO, TIOCGWINSZ, &size) < 0) return -1;
    *rows = size.ws_row;
    *cols = size.ws_col;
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
