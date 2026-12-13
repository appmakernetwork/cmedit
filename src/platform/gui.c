/* Zero-dependency native GUI window backend for CMeDit (plan 0049 Phase 3).
 *
 * Adapted from the original CMeDit cbits/cmedit_gui.c under GPL-3.0.
 * Implements direct wire-protocol clients for BOTH Wayland ($WAYLAND_DISPLAY)
 * and X11 ($DISPLAY) using only standard POSIX sockets and shared memory
 * (zero -lX11 / -lwayland-client link dependencies, so static release builds
 * and headless environments compile and link without extra libraries).
 */

#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ipc.h>
#include <sys/mman.h>
#include <sys/shm.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/un.h>
#include <unistd.h>

/* Event kinds shared with src/platform/gui.rs */
#define GUI_EV_NONE       0
#define GUI_EV_KEY        1
#define GUI_EV_MOUSE_BTN  2
#define GUI_EV_MOUSE_MOVE 3
#define GUI_EV_MOUSE_WHL  4
#define GUI_EV_RESIZE     5
#define GUI_EV_EXPOSE     6
#define GUI_EV_FOCUS      7
#define GUI_EV_CLOSE      8

/* Special key codes (negative or >= 0x110000; Unicode codepoints are >= 0) */
#define GUI_KEY_ENTER     0x110001
#define GUI_KEY_ESC       0x110002
#define GUI_KEY_BS        0x110003
#define GUI_KEY_TAB       0x110004
#define GUI_KEY_UP        0x110005
#define GUI_KEY_DOWN      0x110006
#define GUI_KEY_LEFT      0x110007
#define GUI_KEY_RIGHT     0x110008
#define GUI_KEY_HOME      0x110009
#define GUI_KEY_END       0x11000A
#define GUI_KEY_PGUP      0x11000B
#define GUI_KEY_PGDN      0x11000C
#define GUI_KEY_DEL       0x11000D
#define GUI_KEY_INS       0x11000E
#define GUI_KEY_F1        0x110011 /* F1..F12 = 0x110011..0x11001C */

/* Modifier bitmask */
#define GUI_MOD_SHIFT 1
#define GUI_MOD_ALT   2
#define GUI_MOD_CTRL  4

typedef struct {
    int32_t kind;
    int32_t a;     /* key code / mouse button / resize w / wheel delta / focus */
    int32_t b;     /* pressed (0/1) / resize h / mouse x */
    int32_t c;     /* mouse y */
    int32_t mods;  /* GUI_MOD_* bitmask */
} CmeditGuiEvent;

/* Backend mode */
static int g_backend = 0; /* 0 = closed, 1 = X11, 2 = Wayland */
static int g_fd = -1;
static int g_win_w = 1120;
static int g_win_h = 760;

/* Scratch conversion buffer for PutImage RGBA->BGRX */
static uint8_t *g_conv_buf = NULL;
static size_t g_conv_cap = 0;

/* ========================================================================
 * Low-level socket I/O helpers
 * ======================================================================== */

static int write_all(int fd, const void *buf, size_t len) {
    const uint8_t *p = (const uint8_t *)buf;
    while (len > 0) {
        ssize_t n = write(fd, p, len);
        if (n < 0) {
            if (errno == EINTR) continue;
            if (errno == EAGAIN || errno == EWOULDBLOCK) {
                struct pollfd pfd = { fd, POLLOUT, 0 };
                if (poll(&pfd, 1, 2000) <= 0) return -1;
                continue;
            }
            return -1;
        }
        p += (size_t)n;
        len -= (size_t)n;
    }
    return 0;
}

static int read_exact(int fd, void *buf, size_t len, int timeout_ms) {
    uint8_t *p = (uint8_t *)buf;
    while (len > 0) {
        struct pollfd pfd = { fd, POLLIN, 0 };
        int r = poll(&pfd, 1, timeout_ms);
        if (r < 0 && errno == EINTR) continue;
        if (r <= 0) return r == 0 && p == (uint8_t *)buf ? 0 : -1;
        ssize_t n = read(fd, p, len);
        if (n < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (n == 0) return -1;
        /* Once a message starts, a short read must not desynchronise
         * the stream, even in a non-blocking batch drain. */
        timeout_ms = 500;
        p += (size_t)n;
        len -= (size_t)n;
    }
    return 1;
}

static uint16_t rd16(const uint8_t *p) {
    return (uint16_t)p[0] | ((uint16_t)p[1] << 8);
}

static uint32_t rd32(const uint8_t *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8)
         | ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

static void wr16(uint8_t *p, uint16_t v) {
    p[0] = (uint8_t)(v & 0xFF);
    p[1] = (uint8_t)((v >> 8) & 0xFF);
}

static void wr32(uint8_t *p, uint32_t v) {
    p[0] = (uint8_t)(v & 0xFF);
    p[1] = (uint8_t)((v >> 8) & 0xFF);
    p[2] = (uint8_t)((v >> 16) & 0xFF);
    p[3] = (uint8_t)((v >> 24) & 0xFF);
}

/* ========================================================================
 * X11 wire-protocol backend
 * ======================================================================== */

static uint32_t g_x_rid_base = 0;
static uint32_t g_x_rid_next = 1;
static uint32_t g_x_root = 0;
static uint32_t g_x_visual = 0;
static uint8_t  g_x_depth = 24;
static uint32_t g_x_max_req_bytes = 65536;
static uint32_t g_x_win = 0;
static uint32_t g_x_gc = 0;
static uint32_t g_x_atom_wm_protocols = 0;
static uint32_t g_x_atom_wm_delete = 0;
static uint32_t g_x_atom_net_wm_name = 0;
static uint32_t g_x_atom_utf8 = 0;
static uint8_t  g_x_min_kc = 8;
static uint8_t  g_x_max_kc = 255;
static uint8_t  g_x_syms_per_kc = 0;
static uint32_t *g_x_keymap = NULL;
static size_t   g_x_keymap_len = 0;

/* X11 MIT-SHM zero-copy state (raw wire protocol, zero -lXext) */
static uint8_t  g_x_shm_opcode = 0;
static uint32_t g_x_shm_seg = 0;
static int      g_x_shmid = -1;
static uint8_t *g_x_shm_addr = NULL;
static int      g_x_shm_w = 0;
static int      g_x_shm_h = 0;
static int      g_x_shm_attached = 0;

/* Tiny ring buffer for X11 events received during sync round-trips */
#define X11_EVQ_CAP 32
static uint8_t  g_x_evq[X11_EVQ_CAP][32];
static int      g_x_evq_head = 0;
static int      g_x_evq_tail = 0;

static void x11_evq_push(const uint8_t raw[32]) {
    int next = (g_x_evq_tail + 1) % X11_EVQ_CAP;
    if (next == g_x_evq_head) return; /* full */
    memcpy(g_x_evq[g_x_evq_tail], raw, 32);
    g_x_evq_tail = next;
}

static int x11_evq_pop(uint8_t out[32]) {
    if (g_x_evq_head == g_x_evq_tail) return 0;
    memcpy(out, g_x_evq[g_x_evq_head], 32);
    g_x_evq_head = (g_x_evq_head + 1) % X11_EVQ_CAP;
    return 1;
}

/* Convert dirty rectangle (dx, dy, dw, dh) from RGBA to BGRX in dst_full (stride w*4). */
static void convert_rect_rgba_to_bgrx(const uint8_t *rgba, uint8_t *dst_full,
                                      int w, int dx, int dy, int dw, int dh) {
    size_t stride = (size_t)w * 4;
    for (int r = 0; r < dh; r++) {
        const uint8_t *src = rgba + (size_t)(dy + r) * stride + (size_t)dx * 4;
        uint8_t *dst = dst_full + (size_t)(dy + r) * stride + (size_t)dx * 4;
        for (int c = 0; c < dw; c++) {
            dst[0] = src[2]; /* B */
            dst[1] = src[1]; /* G */
            dst[2] = src[0]; /* R */
            dst[3] = 0xFF;
            src += 4;
            dst += 4;
        }
    }
}

static int x11_query_shm(void) {
    const char *name = "MIT-SHM";
    size_t n = 7;
    size_t pad = (4 - (n & 3)) & 3;
    size_t tot = 8 + n + pad;
    uint8_t req[32];
    memset(req, 0, tot);
    req[0] = 98; /* QueryExtension */
    wr16(req + 2, (uint16_t)(tot / 4));
    wr16(req + 4, (uint16_t)n);
    memcpy(req + 8, name, n);
    if (write_all(g_fd, req, tot) < 0) return 0;
    uint8_t major = 0;
    for (;;) {
        uint8_t rep[32];
        if (read_exact(g_fd, rep, 32, 1000) <= 0) return 0;
        if (rep[0] == 1) {
            uint32_t extra = rd32(rep + 4) * 4;
            while (extra > 0) {
                uint8_t skip[64];
                size_t c = extra < sizeof(skip) ? extra : sizeof(skip);
                if (read_exact(g_fd, skip, c, 500) <= 0) return 0;
                extra -= (uint32_t)c;
            }
            if (rep[8] != 0 && rep[9] != 0) major = rep[9];
            break;
        }
        if (rep[0] == 0) return 0;
        x11_evq_push(rep);
    }
    if (!major) return 0;

    /* Verify ShmQueryVersion (minor opcode 0) */
    uint8_t qv[4];
    qv[0] = major;
    qv[1] = 0; /* X_ShmQueryVersion */
    wr16(qv + 2, 1);
    if (write_all(g_fd, qv, 4) < 0) return 0;
    for (;;) {
        uint8_t rep[32];
        if (read_exact(g_fd, rep, 32, 1000) <= 0) return 0;
        if (rep[0] == 1) {
            uint32_t extra = rd32(rep + 4) * 4;
            while (extra > 0) {
                uint8_t skip[64];
                size_t c = extra < sizeof(skip) ? extra : sizeof(skip);
                if (read_exact(g_fd, skip, c, 500) <= 0) return 0;
                extra -= (uint32_t)c;
            }
            g_x_shm_opcode = major;
            return 1;
        }
        if (rep[0] == 0) return 0;
        x11_evq_push(rep);
    }
}

static void x11_shm_free(void) {
    if (g_x_shm_attached && g_fd >= 0 && g_x_shm_opcode && g_x_shm_seg) {
        uint8_t det[8];
        det[0] = g_x_shm_opcode;
        det[1] = 2; /* X_ShmDetach */
        wr16(det + 2, 2);
        wr32(det + 4, g_x_shm_seg);
        write_all(g_fd, det, 8);
    }
    g_x_shm_attached = 0;
    if (g_x_shm_addr) {
        shmdt(g_x_shm_addr);
        g_x_shm_addr = NULL;
    }
    if (g_x_shmid >= 0) {
        shmctl(g_x_shmid, IPC_RMID, NULL);
        g_x_shmid = -1;
    }
    g_x_shm_w = 0;
    g_x_shm_h = 0;
}

static int x11_shm_ensure(int w, int h) {
    if (!g_x_shm_opcode || w <= 0 || h <= 0) return 0;
    if (g_x_shm_attached && g_x_shm_w == w && g_x_shm_h == h && g_x_shm_addr) return 1;

    x11_shm_free();
    size_t sz = (size_t)w * (size_t)h * 4;
    int shmid = shmget(IPC_PRIVATE, sz, IPC_CREAT | 0600);
    if (shmid < 0) {
        g_x_shm_opcode = 0;
        return 0;
    }
    void *addr = shmat(shmid, NULL, 0);
    if (addr == (void *)-1) {
        shmctl(shmid, IPC_RMID, NULL);
        g_x_shm_opcode = 0;
        return 0;
    }
    if (!g_x_shm_seg) g_x_shm_seg = g_x_rid_base + (g_x_rid_next++);

    /* ShmAttach (minor 1) + GetInputFocus (opcode 43) sync check so remote X11
     * (where ShmAttach returns BadAccess) falls back cleanly to PutImage. */
    uint8_t att[16];
    memset(att, 0, sizeof(att));
    att[0] = g_x_shm_opcode;
    att[1] = 1; /* X_ShmAttach */
    wr16(att + 2, 4);
    wr32(att + 4, g_x_shm_seg);
    wr32(att + 8, (uint32_t)shmid);
    att[12] = 0; /* read_only = False */
    uint8_t sync_req[4] = { 43 /* GetInputFocus */, 0, 1, 0 };
    if (write_all(g_fd, att, sizeof(att)) < 0 || write_all(g_fd, sync_req, 4) < 0) {
        shmdt(addr);
        shmctl(shmid, IPC_RMID, NULL);
        g_x_shm_opcode = 0;
        return 0;
    }
    int saw_err = 0;
    for (;;) {
        uint8_t rep[32];
        if (read_exact(g_fd, rep, 32, 1000) <= 0) {
            saw_err = 1;
            break;
        }
        if (rep[0] == 0) {
            saw_err = 1;
            continue;
        }
        if (rep[0] == 1) {
            uint32_t extra = rd32(rep + 4) * 4;
            while (extra > 0) {
                uint8_t skip[64];
                size_t c = extra < sizeof(skip) ? extra : sizeof(skip);
                if (read_exact(g_fd, skip, c, 500) <= 0) break;
                extra -= (uint32_t)c;
            }
            break;
        }
        x11_evq_push(rep);
    }
    if (saw_err) {
        shmdt(addr);
        shmctl(shmid, IPC_RMID, NULL);
        g_x_shm_opcode = 0;
        return 0;
    }
    /* Mark IPC_RMID immediately now that X server has attached: guarantees zero
     * leaked SysV SHM segments even on SIGKILL. */
    shmctl(shmid, IPC_RMID, NULL);
    g_x_shmid = -1;
    g_x_shm_addr = (uint8_t *)addr;
    g_x_shm_w = w;
    g_x_shm_h = h;
    g_x_shm_attached = 1;
    return 1;
}

/* Read big-endian 16-bit for .Xauthority */
static int xauth_read_u16(FILE *f, uint16_t *out) {
    uint8_t b[2];
    if (fread(b, 1, 2, f) != 2) return 0;
    *out = ((uint16_t)b[0] << 8) | (uint16_t)b[1];
    return 1;
}

static int xauth_read_str(FILE *f, char *buf, size_t cap, uint16_t *out_len) {
    uint16_t n = 0;
    if (!xauth_read_u16(f, &n)) return 0;
    if (out_len) *out_len = n;
    if (n == 0) { if (cap > 0) buf[0] = '\0'; return 1; }
    if (n < cap) {
        if (fread(buf, 1, n, f) != n) return 0;
        buf[n] = '\0';
        return 1;
    }
    if (fseek(f, n, SEEK_CUR) != 0) return 0;
    if (cap > 0) buf[0] = '\0';
    return 1;
}

static int x11_load_auth(int disp_num, char *name, size_t name_cap,
                         uint8_t *data, size_t data_cap,
                         uint16_t *name_len, uint16_t *data_len) {
    *name_len = 0;
    *data_len = 0;
    const char *path = getenv("XAUTHORITY");
    char fallback[512];
    if (!path || !path[0]) {
        const char *home = getenv("HOME");
        if (!home) return 0;
        snprintf(fallback, sizeof(fallback), "%s/.Xauthority", home);
        path = fallback;
    }
    FILE *f = fopen(path, "rb");
    if (!f) return 0;

    char disp_str[32];
    snprintf(disp_str, sizeof(disp_str), "%d", disp_num);
    uint16_t fam = 0;
    while (xauth_read_u16(f, &fam)) {
        char addr[256], num[64], aname[128];
        uint8_t adata[128];
        uint16_t alen = 0, nlen = 0, namel = 0, datal = 0;
        if (!xauth_read_str(f, addr, sizeof(addr), &alen)) break;
        if (!xauth_read_str(f, num, sizeof(num), &nlen)) break;
        if (!xauth_read_str(f, aname, sizeof(aname), &namel)) break;
        if (!xauth_read_str(f, (char *)adata, sizeof(adata), &datal)) break;
        if ((num[0] == '\0' || strcmp(num, disp_str) == 0)
            && namel > 0 && namel < name_cap && datal < data_cap) {
            memcpy(name, aname, namel);
            memcpy(data, adata, datal);
            *name_len = namel;
            *data_len = datal;
            fclose(f);
            return 1;
        }
    }
    fclose(f);
    return 0;
}

static uint32_t x11_intern_atom(const char *atom_name) {
    size_t n = strlen(atom_name);
    size_t pad = (4 - (n & 3)) & 3;
    size_t tot = 8 + n + pad;
    uint8_t req[256];
    if (tot > sizeof(req)) return 0;
    memset(req, 0, tot);
    req[0] = 16; /* InternAtom */
    req[1] = 0;  /* only_if_exists = false */
    wr16(req + 2, (uint16_t)(tot / 4));
    wr16(req + 4, (uint16_t)n);
    memcpy(req + 8, atom_name, n);
    if (write_all(g_fd, req, tot) < 0) return 0;
    for (;;) {
        uint8_t rep[32];
        if (read_exact(g_fd, rep, 32, 1500) <= 0) return 0;
        if (rep[0] == 1) { /* Reply */
            uint32_t extra = rd32(rep + 4) * 4;
            while (extra > 0) {
                uint8_t skip[64];
                size_t chunk = extra < sizeof(skip) ? extra : sizeof(skip);
                if (read_exact(g_fd, skip, chunk, 1000) <= 0) return 0;
                extra -= (uint32_t)chunk;
            }
            return rd32(rep + 8);
        }
        if (rep[0] == 0) return 0; /* Error */
    }
}

static void x11_fetch_keymap(void) {
    uint8_t req[8];
    int count = (int)g_x_max_kc - (int)g_x_min_kc + 1;
    if (count <= 0) return;
    memset(req, 0, sizeof(req));
    req[0] = 101; /* GetKeyboardMapping */
    wr16(req + 2, 2);
    req[4] = g_x_min_kc;
    req[5] = (uint8_t)(count > 255 ? 255 : count);
    if (write_all(g_fd, req, 8) < 0) return;
    for (;;) {
        uint8_t rep[32];
        if (read_exact(g_fd, rep, 32, 1500) <= 0) return;
        if (rep[0] == 1) {
            uint8_t spk = rep[1];
            uint32_t words = rd32(rep + 4);
            free(g_x_keymap);
            g_x_keymap = NULL;
            g_x_keymap_len = 0;
            g_x_syms_per_kc = spk;
            if (words > 0 && words < 65536) {
                g_x_keymap = (uint32_t *)malloc((size_t)words * 4);
                if (g_x_keymap) {
                    if (read_exact(g_fd, g_x_keymap, (size_t)words * 4, 1500) > 0) {
                        g_x_keymap_len = words;
                    } else {
                        free(g_x_keymap);
                        g_x_keymap = NULL;
                    }
                }
            }
            return;
        }
        if (rep[0] == 0) return;
    }
}

static void x11_change_prop(uint32_t win, uint32_t prop, uint32_t type,
                            uint8_t fmt, const void *data, size_t n_bytes) {
    size_t pad = (4 - (n_bytes & 3)) & 3;
    size_t tot = 24 + n_bytes + pad;
    uint8_t *req = (uint8_t *)calloc(1, tot);
    if (!req) return;
    req[0] = 18; /* ChangeProperty */
    req[1] = 0;  /* Replace */
    wr16(req + 2, (uint16_t)(tot / 4));
    wr32(req + 4, win);
    wr32(req + 8, prop);
    wr32(req + 12, type);
    req[16] = fmt;
    wr32(req + 20, (uint32_t)(n_bytes / (fmt / 8)));
    if (n_bytes > 0) memcpy(req + 24, data, n_bytes);
    write_all(g_fd, req, tot);
    free(req);
}

static int x11_open(int width, int height, const char *title) {
    const char *disp = getenv("DISPLAY");
    if (!disp || !disp[0]) return 0;
    const char *colon = strrchr(disp, ':');
    if (!colon) return 0;
    int disp_num = atoi(colon + 1);

    int fd = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
    if (fd < 0) return 0;
    struct sockaddr_un sa;
    memset(&sa, 0, sizeof(sa));
    sa.sun_family = AF_UNIX;
    snprintf(sa.sun_path, sizeof(sa.sun_path), "/tmp/.X11-unix/X%d", disp_num);
    if (connect(fd, (struct sockaddr *)&sa, sizeof(sa)) < 0) {
        close(fd);
        return 0;
    }

    char aname[128];
    uint8_t adata[128];
    uint16_t nlen = 0, dlen = 0;
    x11_load_auth(disp_num, aname, sizeof(aname), adata, sizeof(adata), &nlen, &dlen);
    size_t npad = (4 - (nlen & 3)) & 3;
    size_t dpad = (4 - (dlen & 3)) & 3;
    size_t hlen = 12 + nlen + npad + dlen + dpad;
    uint8_t hs[512];
    if (hlen > sizeof(hs)) { close(fd); return 0; }
    memset(hs, 0, hlen);
    hs[0] = 'l'; /* LSBFirst */
    wr16(hs + 2, 11); /* X11 */
    wr16(hs + 4, 0);
    wr16(hs + 6, nlen);
    wr16(hs + 8, dlen);
    if (nlen > 0) memcpy(hs + 12, aname, nlen);
    if (dlen > 0) memcpy(hs + 12 + nlen + npad, adata, dlen);
    if (write_all(fd, hs, hlen) < 0) { close(fd); return 0; }

    uint8_t hdr[8];
    if (read_exact(fd, hdr, 8, 2000) <= 0 || hdr[0] != 1) {
        close(fd);
        return 0;
    }
    uint32_t body_len = (uint32_t)rd16(hdr + 6) * 4;
    uint8_t *body = (uint8_t *)malloc(body_len);
    if (!body) { close(fd); return 0; }
    if (read_exact(fd, body, body_len, 2000) <= 0) {
        free(body);
        close(fd);
        return 0;
    }

    /* Parse X11 Setup body */
    if (body_len < 32) { free(body); close(fd); return 0; }
    g_x_rid_base = rd32(body + 4);
    g_x_rid_next = 1;
    uint16_t vendor_len = rd16(body + 16);
    uint16_t max_req = rd16(body + 18);
    uint8_t n_formats = body[21];
    g_x_min_kc = body[26];
    g_x_max_kc = body[27];
    g_x_max_req_bytes = (uint32_t)max_req * 4;
    if (g_x_max_req_bytes < 16384) g_x_max_req_bytes = 16384;
    if (g_x_max_req_bytes > 262144) g_x_max_req_bytes = 262144;

    size_t vpad = (4 - (vendor_len & 3)) & 3;
    size_t off = 32 + vendor_len + vpad + (size_t)n_formats * 8;
    if (off + 40 > body_len) { free(body); close(fd); return 0; }
    g_x_root = rd32(body + off);
    g_x_visual = rd32(body + off + 32);
    g_x_depth = body[off + 38];
    free(body);

    g_fd = fd;
    g_backend = 1;
    g_win_w = width > 64 ? width : 1120;
    g_win_h = height > 64 ? height : 760;

    g_x_win = g_x_rid_base + (g_x_rid_next++);
    g_x_gc  = g_x_rid_base + (g_x_rid_next++);

    /* CreateWindow (opcode 1): event_mask | back_pixel */
    uint32_t ev_mask =
          (1u << 0)  /* KeyPress */
        | (1u << 2)  /* ButtonPress */
        | (1u << 3)  /* ButtonRelease */
        | (1u << 6)  /* PointerMotion */
        | (1u << 15) /* Exposure */
        | (1u << 17) /* StructureNotify */
        | (1u << 21);/* FocusChange */
    uint8_t cw_req[40];
    memset(cw_req, 0, sizeof(cw_req));
    cw_req[0] = 1; /* CreateWindow */
    cw_req[1] = g_x_depth;
    wr16(cw_req + 2, 10); /* 40 / 4 */
    wr32(cw_req + 4, g_x_win);
    wr32(cw_req + 8, g_x_root);
    wr16(cw_req + 12, 0);
    wr16(cw_req + 14, 0);
    wr16(cw_req + 16, (uint16_t)g_win_w);
    wr16(cw_req + 18, (uint16_t)g_win_h);
    wr16(cw_req + 20, 0); /* border_width */
    wr16(cw_req + 22, 1); /* InputOutput */
    wr32(cw_req + 24, g_x_visual);
    wr32(cw_req + 28, 0x00000802u); /* CWBackPixel (2) | CWEventMask (0x800) */
    wr32(cw_req + 32, 0x181818u);
    wr32(cw_req + 36, ev_mask);
    if (write_all(g_fd, cw_req, sizeof(cw_req)) < 0) { close(g_fd); g_fd = -1; g_backend = 0; return 0; }

    /* CreateGC (opcode 55) */
    uint8_t gc_req[20];
    memset(gc_req, 0, sizeof(gc_req));
    gc_req[0] = 55;
    wr16(gc_req + 2, 5);
    wr32(gc_req + 4, g_x_gc);
    wr32(gc_req + 8, g_x_win);
    wr32(gc_req + 12, 0x00010000u); /* GCGraphicsExposures */
    wr32(gc_req + 16, 0);           /* False: avoid NoExpose traffic */
    write_all(g_fd, gc_req, sizeof(gc_req));

    /* WM_PROTOCOLS + WM_DELETE_WINDOW + window title */
    g_x_atom_wm_protocols = x11_intern_atom("WM_PROTOCOLS");
    g_x_atom_wm_delete    = x11_intern_atom("WM_DELETE_WINDOW");
    g_x_atom_net_wm_name  = x11_intern_atom("_NET_WM_NAME");
    g_x_atom_utf8         = x11_intern_atom("UTF8_STRING");
    if (g_x_atom_wm_protocols && g_x_atom_wm_delete) {
        uint8_t atom_buf[4];
        wr32(atom_buf, g_x_atom_wm_delete);
        x11_change_prop(g_x_win, g_x_atom_wm_protocols, 4 /* XA_ATOM */, 32, atom_buf, 4);
    }
    if (title && title[0]) {
        x11_change_prop(g_x_win, 39 /* XA_WM_NAME */, 31 /* XA_STRING */, 8, title, strlen(title));
        if (g_x_atom_net_wm_name && g_x_atom_utf8) {
            x11_change_prop(g_x_win, g_x_atom_net_wm_name, g_x_atom_utf8, 8, title, strlen(title));
        }
    }

    x11_fetch_keymap();
    g_x_shm_opcode = 0;
    g_x_shm_seg = 0;
    g_x_evq_head = g_x_evq_tail = 0;
    if (x11_query_shm()) {
        x11_shm_ensure(g_win_w, g_win_h);
    }

    /* MapWindow (opcode 8) */
    uint8_t map_req[8];
    memset(map_req, 0, sizeof(map_req));
    map_req[0] = 8;
    wr16(map_req + 2, 2);
    wr32(map_req + 4, g_x_win);
    write_all(g_fd, map_req, sizeof(map_req));
    return 1;
}

static int x11_present_rect(const uint8_t *rgba, int w, int h,
                            int dx, int dy, int dw, int dh) {
    if (g_fd < 0 || !rgba || w <= 0 || h <= 0) return -1;
    if (dx < 0) { dw += dx; dx = 0; }
    if (dy < 0) { dh += dy; dy = 0; }
    if (dx + dw > w) dw = w - dx;
    if (dy + dh > h) dh = h - dy;
    if (dw <= 0 || dh <= 0) return 0;

    /* Fast path: zero-copy MIT-SHM ShmPutImage of the dirty rectangle (40-byte wire packet!) */
    if (g_x_shm_opcode) {
        int was_same = (g_x_shm_attached && g_x_shm_w == w && g_x_shm_h == h);
        if (x11_shm_ensure(w, h)) {
            if (!was_same) {
                /* Freshly attached SHM buffer: populate full frame once. */
                dx = 0; dy = 0; dw = w; dh = h;
            }
            convert_rect_rgba_to_bgrx(rgba, g_x_shm_addr, w, dx, dy, dw, dh);
            uint8_t req[40];
            memset(req, 0, sizeof(req));
            req[0] = g_x_shm_opcode;
            req[1] = 3; /* X_ShmPutImage */
            wr16(req + 2, 10); /* 40 / 4 */
            wr32(req + 4, g_x_win);
            wr32(req + 8, g_x_gc);
            wr16(req + 12, (uint16_t)w);
            wr16(req + 14, (uint16_t)h);
            wr16(req + 16, (uint16_t)dx);
            wr16(req + 18, (uint16_t)dy);
            wr16(req + 20, (uint16_t)dw);
            wr16(req + 22, (uint16_t)dh);
            wr16(req + 24, (uint16_t)dx);
            wr16(req + 26, (uint16_t)dy);
            req[28] = g_x_depth;
            req[29] = 2; /* ZPixmap */
            req[30] = 0; /* send_event = False */
            wr32(req + 32, g_x_shm_seg);
            wr32(req + 36, 0); /* offset */
            return write_all(g_fd, req, sizeof(req));
        }
    }

    /* Fallback: chunked partial-rect PutImage over Unix socket */
    size_t src_stride = (size_t)w * 4;
    size_t rect_row_bytes = (size_t)dw * 4;
    size_t max_payload = g_x_max_req_bytes > 256 ? g_x_max_req_bytes - 256 : 16128;
    int band_rows = (int)(max_payload / rect_row_bytes);
    if (band_rows < 1) band_rows = 1;
    if (band_rows > dh) band_rows = dh;

    size_t need = 24 + (size_t)band_rows * rect_row_bytes;
    if (need > g_conv_cap) {
        uint8_t *nb = (uint8_t *)realloc(g_conv_buf, need);
        if (!nb) return -1;
        g_conv_buf = nb;
        g_conv_cap = need;
    }

    for (int ry = 0; ry < dh; ry += band_rows) {
        int bh = (ry + band_rows <= dh) ? band_rows : (dh - ry);
        size_t pix_bytes = (size_t)bh * rect_row_bytes;
        size_t tot = 24 + pix_bytes;
        uint8_t *req = g_conv_buf;
        req[0] = 72; /* PutImage */
        req[1] = 2;  /* ZPixmap */
        wr16(req + 2, (uint16_t)(tot / 4));
        wr32(req + 4, g_x_win);
        wr32(req + 8, g_x_gc);
        wr16(req + 12, (uint16_t)dw);
        wr16(req + 14, (uint16_t)bh);
        wr16(req + 16, (uint16_t)dx);
        wr16(req + 18, (uint16_t)(dy + ry));
        req[20] = 0;
        req[21] = g_x_depth;
        req[22] = 0;
        req[23] = 0;

        uint8_t *dst = req + 24;
        for (int r = 0; r < bh; r++) {
            const uint8_t *src = rgba + (size_t)(dy + ry + r) * src_stride + (size_t)dx * 4;
            for (int c = 0; c < dw; c++) {
                dst[0] = src[2]; /* B */
                dst[1] = src[1]; /* G */
                dst[2] = src[0]; /* R */
                dst[3] = 0xFF;
                src += 4;
                dst += 4;
            }
        }
        if (write_all(g_fd, req, tot) < 0) return -1;
    }
    return 0;
}

static int32_t x11_keysym_to_gui(uint32_t ks) {
    if (ks == 0) return -1;
    if (ks >= 0x20 && ks <= 0x7E) return (int32_t)ks;
    if (ks >= 0xA0 && ks <= 0xFF) return (int32_t)ks;
    if ((ks & 0x01000000u) != 0) return (int32_t)(ks & 0x00FFFFFFu);
    switch (ks) {
        case 0xFF08: return GUI_KEY_BS;
        case 0xFF09: return GUI_KEY_TAB;
        case 0xFE20: return GUI_KEY_TAB; /* ISO_Left_Tab */
        case 0xFF0D: return GUI_KEY_ENTER;
        case 0xFF8D: return GUI_KEY_ENTER;
        case 0xFF1B: return GUI_KEY_ESC;
        case 0xFF50: return GUI_KEY_HOME;
        case 0xFF51: return GUI_KEY_LEFT;
        case 0xFF52: return GUI_KEY_UP;
        case 0xFF53: return GUI_KEY_RIGHT;
        case 0xFF54: return GUI_KEY_DOWN;
        case 0xFF55: return GUI_KEY_PGUP;
        case 0xFF56: return GUI_KEY_PGDN;
        case 0xFF57: return GUI_KEY_END;
        case 0xFF63: return GUI_KEY_INS;
        case 0xFFFF: return GUI_KEY_DEL;
        default:
            if (ks >= 0xFFBE && ks <= 0xFFC9) {
                return GUI_KEY_F1 + (int32_t)(ks - 0xFFBE);
            }
            return -1;
    }
}

static int32_t x11_mods(uint16_t st) {
    int32_t m = 0;
    if (st & 0x01) m |= GUI_MOD_SHIFT;
    if (st & 0x04) m |= GUI_MOD_CTRL;
    if (st & 0x08) m |= GUI_MOD_ALT;
    return m;
}

static int x11_poll_event(int timeout_ms, CmeditGuiEvent *ev) {
    memset(ev, 0, sizeof(*ev));
    for (;;) {
        uint8_t raw[32];
        if (!x11_evq_pop(raw)) {
            int r = read_exact(g_fd, raw, 32, timeout_ms);
            if (r <= 0) return r;
        }
        timeout_ms = 0; /* after first event/skip, don't block again unnecessarily unless looping */
        uint8_t code = raw[0] & 0x7F;
        if (code == 1) {
            /* Unexpected reply: drain extra words */
            uint32_t extra = rd32(raw + 4) * 4;
            while (extra > 0) {
                uint8_t skip[64];
                size_t chunk = extra < sizeof(skip) ? extra : sizeof(skip);
                if (read_exact(g_fd, skip, chunk, 500) <= 0) return -1;
                extra -= (uint32_t)chunk;
            }
            continue;
        }
        if (code == 0) continue; /* Error packet */

        if (code == 2) { /* KeyPress */
            uint8_t kc = raw[1];
            uint16_t st = rd16(raw + 28);
            int shift = (st & 0x01) != 0;
            int caps  = (st & 0x02) != 0;
            uint32_t ks = 0;
            if (g_x_keymap && g_x_syms_per_kc > 0 && kc >= g_x_min_kc) {
                size_t base = (size_t)(kc - g_x_min_kc) * (size_t)g_x_syms_per_kc;
                if (base < g_x_keymap_len) {
                    uint32_t k0 = g_x_keymap[base];
                    uint32_t k1 = (g_x_syms_per_kc > 1 && base + 1 < g_x_keymap_len) ? g_x_keymap[base + 1] : 0;
                    if (shift && k1 != 0) ks = k1;
                    else ks = k0;
                    if (caps && ks >= 'a' && ks <= 'z') ks -= 32;
                    else if (caps && shift && ks >= 'A' && ks <= 'Z') ks += 32;
                }
            }
            int32_t gk = x11_keysym_to_gui(ks);
            if (gk < 0) continue;
            ev->kind = GUI_EV_KEY;
            ev->a    = gk;
            ev->mods = x11_mods(st);
            return 1;
        }
        if (code == 4 || code == 5) { /* ButtonPress / ButtonRelease */
            uint8_t btn = raw[1];
            int16_t ex = (int16_t)rd16(raw + 24);
            int16_t ey = (int16_t)rd16(raw + 26);
            uint16_t st = rd16(raw + 28);
            if ((btn == 4 || btn == 5 || btn == 6 || btn == 7) && code == 4) {
                ev->kind = GUI_EV_MOUSE_WHL;
                ev->a    = (btn == 4) ? 1 : (btn == 5) ? -1 : (btn == 6) ? 2 : -2;
                ev->b    = ex;
                ev->c    = ey;
                ev->mods = x11_mods(st);
                return 1;
            }
            if (btn >= 1 && btn <= 3) {
                ev->kind = GUI_EV_MOUSE_BTN;
                ev->a    = btn; /* 1=L, 2=M, 3=R */
                ev->b    = (code == 4) ? 1 : 0;
                ev->c    = ((int32_t)(uint16_t)ex) | (int32_t)((uint32_t)(uint16_t)ey << 16);
                ev->mods = x11_mods(st);
                return 1;
            }
            continue;
        }
        if (code == 6) { /* MotionNotify */
            int16_t ex = (int16_t)rd16(raw + 24);
            int16_t ey = (int16_t)rd16(raw + 26);
            uint16_t st = rd16(raw + 28);
            { /* Hover and button motion share the same pixel events. */
                ev->kind = GUI_EV_MOUSE_MOVE;
                ev->a    = (st & 0x100) ? 1 : (st & 0x200) ? 2 : (st & 0x400) ? 3 : 0;
                ev->b    = ex;
                ev->c    = ey;
                ev->mods = x11_mods(st);
                return 1;
            }
            continue;
        }
        if (code == 12) { /* Expose */
            if (rd16(raw + 16) == 0) { /* count == 0: last expose in batch */
                ev->kind = GUI_EV_EXPOSE;
                return 1;
            }
            continue;
        }
        if (code == 22) { /* ConfigureNotify */
            int nw = (int)rd16(raw + 20);
            int nh = (int)rd16(raw + 22);
            if (nw > 0 && nh > 0 && (nw != g_win_w || nh != g_win_h)) {
                g_win_w = nw;
                g_win_h = nh;
                ev->kind = GUI_EV_RESIZE;
                ev->a    = nw;
                ev->b    = nh;
                return 1;
            }
            continue;
        }
        if (code == 9 || code == 10) { /* FocusIn / FocusOut */
            ev->kind = GUI_EV_FOCUS;
            ev->a    = (code == 9) ? 1 : 0;
            return 1;
        }
        if (code == 33) { /* ClientMessage */
            uint32_t proto = rd32(raw + 12);
            if (proto == g_x_atom_wm_delete && g_x_atom_wm_delete != 0) {
                ev->kind = GUI_EV_CLOSE;
                return 1;
            }
            continue;
        }
    }
}

/* ========================================================================
 * Wayland wire-protocol backend (wl_compositor + wl_shm + xdg_wm_base + wl_seat)
 * ======================================================================== */

static uint32_t g_wl_next_id = 2;
static uint32_t g_wl_compositor = 0;
static uint32_t g_wl_shm = 0;
static uint32_t g_wl_xdg_wm = 0;
static uint32_t g_wl_seat = 0;
static uint32_t g_wl_surface = 0;
static uint32_t g_wl_xdg_surf = 0;
static uint32_t g_wl_toplevel = 0;
static uint32_t g_wl_kbd = 0;
static uint32_t g_wl_ptr = 0;
static int      g_wl_shm_fd = -1;
static uint8_t *g_wl_shm_map = NULL;
static size_t   g_wl_shm_size = 0;
static uint32_t g_wl_pool_id = 0;
static uint32_t g_wl_buf_id[2] = { 0, 0 };
static int      g_wl_buf_busy[2] = { 0, 0 };
/* Keep sparse damage across buffer swaps. The previous contents of
 * the other buffer stay untouched until the compositor releases it. */
#define MAX_RECTS 32
static int g_missed[2] = {0,0};
static int32_t g_dirty[2][MAX_RECTS][4];
static int      g_wl_buf_w = 0;
static int      g_wl_buf_h = 0;
static int32_t  g_wl_ptr_x = 0;
static int32_t  g_wl_ptr_y = 0;
static int32_t  g_wl_mods = 0;
static int      g_wl_btn_down = 0;
static int      g_wl_configured = 0;

static int wl_send_msg(uint32_t obj, uint16_t op, const uint32_t *words, size_t nwords, int send_fd) {
    uint32_t buf[64];
    size_t tot = (2 + nwords) * 4;
    if (2 + nwords > 64) return -1;
    buf[0] = obj;
    buf[1] = ((uint32_t)tot << 16) | (uint32_t)op;
    if (nwords > 0) memcpy(&buf[2], words, nwords * 4);
    struct iovec iov = { buf, tot };
    struct msghdr msg;
    memset(&msg, 0, sizeof(msg));
    msg.msg_iov = &iov;
    msg.msg_iovlen = 1;
    char cbuf[CMSG_SPACE(sizeof(int))];
    if (send_fd >= 0) {
        msg.msg_control = cbuf;
        msg.msg_controllen = sizeof(cbuf);
        struct cmsghdr *cm = CMSG_FIRSTHDR(&msg);
        cm->cmsg_level = SOL_SOCKET;
        cm->cmsg_type  = SCM_RIGHTS;
        cm->cmsg_len   = CMSG_LEN(sizeof(int));
        memcpy(CMSG_DATA(cm), &send_fd, sizeof(int));
    }
    return sendmsg(g_fd, &msg, MSG_NOSIGNAL) < 0 ? -1 : 0;
}

static int wl_create_memfd(size_t sz) {
    int fd = -1;
#ifdef SYS_memfd_create
    fd = (int)syscall(SYS_memfd_create, "cmedit-gui", 1 /* MFD_CLOEXEC */);
#endif
    if (fd < 0) {
        char name[64];
        snprintf(name, sizeof(name), "/cmedit-gui-%d", (int)getpid());
        fd = shm_open(name, O_RDWR | O_CREAT | O_EXCL, 0600);
        if (fd >= 0) shm_unlink(name);
    }
    if (fd < 0) return -1;
    if (ftruncate(fd, (off_t)sz) < 0) { close(fd); return -1; }
    return fd;
}

/* Minimal Linux evdev keycode -> CMeDit GUI keycode translation (US layout). */
static int32_t evdev_to_gui(uint32_t kc, int shift) {
    static const char *lo = "  1234567890-=  qwertyuiop[]  asdfghjkl;'` \\zxcvbnm,./";
    static const char *hi = "  !@#$%^&*()_+  QWERTYUIOP{}  ASDFGHJKL:\"~ |ZXCVBNM<>?";
    if (kc == 57) return ' ';
    if (kc == 28 || kc == 96) return GUI_KEY_ENTER;
    if (kc == 1)  return GUI_KEY_ESC;
    if (kc == 14) return GUI_KEY_BS;
    if (kc == 15) return GUI_KEY_TAB;
    if (kc == 103) return GUI_KEY_UP;
    if (kc == 108) return GUI_KEY_DOWN;
    if (kc == 105) return GUI_KEY_LEFT;
    if (kc == 106) return GUI_KEY_RIGHT;
    if (kc == 102) return GUI_KEY_HOME;
    if (kc == 107) return GUI_KEY_END;
    if (kc == 104) return GUI_KEY_PGUP;
    if (kc == 109) return GUI_KEY_PGDN;
    if (kc == 111) return GUI_KEY_DEL;
    if (kc == 110) return GUI_KEY_INS;
    if (kc >= 59 && kc <= 68) return GUI_KEY_F1 + (int32_t)(kc - 59);
    if (kc == 87) return GUI_KEY_F1 + 10;
    if (kc == 88) return GUI_KEY_F1 + 11;
    if (kc < 54) {
        char c = shift ? hi[kc] : lo[kc];
        if (c != ' ') return (int32_t)(unsigned char)c;
    }
    return -1;
}

static int wl_bind_global(uint32_t reg_id, uint32_t name, const char *iface, uint32_t ver, uint32_t new_id) {
    uint32_t words[32];
    size_t ilen = strlen(iface) + 1;
    size_t iwords = (ilen + 3) / 4;
    if (3 + iwords > 32) return -1;
    words[0] = name;
    words[1] = (uint32_t)ilen;
    memset(&words[2], 0, iwords * 4);
    memcpy(&words[2], iface, ilen);
    words[2 + iwords] = ver;
    words[3 + iwords] = new_id;
    return wl_send_msg(reg_id, 0 /* bind */, words, 4 + iwords, -1);
}

static void wl_set_title_str(const char *title) {
    if (!g_wl_toplevel || !title) return;
    uint32_t words[48];
    size_t len = strlen(title) + 1;
    if (len > 160) len = 160;
    size_t nw = (len + 3) / 4;
    words[0] = (uint32_t)len;
    memset(&words[1], 0, nw * 4);
    memcpy(&words[1], title, len - 1);
    wl_send_msg(g_wl_toplevel, 2 /* set_title */, words, 1 + nw, -1);
}

static int wl_open(int width, int height, const char *title) {
    const char *wdisp = getenv("WAYLAND_DISPLAY");
    const char *xdir  = getenv("XDG_RUNTIME_DIR");
    if (!wdisp || !wdisp[0] || !xdir || !xdir[0]) return 0;

    int fd = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
    if (fd < 0) return 0;
    struct sockaddr_un sa;
    memset(&sa, 0, sizeof(sa));
    sa.sun_family = AF_UNIX;
    if (wdisp[0] == '/')
        snprintf(sa.sun_path, sizeof(sa.sun_path), "%s", wdisp);
    else
        snprintf(sa.sun_path, sizeof(sa.sun_path), "%s/%s", xdir, wdisp);
    if (connect(fd, (struct sockaddr *)&sa, sizeof(sa)) < 0) {
        close(fd);
        return 0;
    }

    g_fd = fd;
    g_wl_next_id = 2;
    g_wl_configured = g_wl_mods = g_wl_btn_down = 0;
    g_wl_compositor = g_wl_shm = g_wl_xdg_wm = g_wl_seat = 0;
    g_wl_surface = g_wl_xdg_surf = g_wl_toplevel = g_wl_kbd = g_wl_ptr = 0;

    uint32_t reg_id = g_wl_next_id++;
    uint32_t sync_id = g_wl_next_id++;
    wl_send_msg(1 /* wl_display */, 1 /* get_registry */, &reg_id, 1, -1);
    wl_send_msg(1 /* wl_display */, 0 /* sync */, &sync_id, 1, -1);

    /* Read registry globals until sync callback fires */
    int synced = 0;
    while (!synced) {
        uint32_t hdr[2];
        if (read_exact(g_fd, hdr, 8, 1500) <= 0) { close(g_fd); g_fd = -1; return 0; }
        uint32_t obj = hdr[0];
        uint16_t op  = (uint16_t)(hdr[1] & 0xFFFF);
        uint16_t sz  = (uint16_t)(hdr[1] >> 16);
        size_t pay   = sz >= 8 ? (size_t)(sz - 8) : 0;
        uint8_t body[512];
        if (pay > sizeof(body)) { close(g_fd); g_fd = -1; return 0; }
        if (pay > 0 && read_exact(g_fd, body, pay, 1500) <= 0) { close(g_fd); g_fd = -1; return 0; }
        if (obj == sync_id && op == 0) { synced = 1; break; }
        if (obj == reg_id && op == 0 && pay >= 12) {
            uint32_t name = rd32(body);
            uint32_t slen = rd32(body + 4);
            if (slen > 0 && slen <= pay - 8 && body[8+slen-1] == 0) {
                const char *iface = (const char *)(body + 8);
                if (strcmp(iface, "wl_compositor") == 0 && !g_wl_compositor) {
                    g_wl_compositor = g_wl_next_id++;
                    wl_bind_global(reg_id, name, "wl_compositor", 4, g_wl_compositor);
                } else if (strcmp(iface, "wl_shm") == 0 && !g_wl_shm) {
                    g_wl_shm = g_wl_next_id++;
                    wl_bind_global(reg_id, name, "wl_shm", 1, g_wl_shm);
                } else if (strcmp(iface, "xdg_wm_base") == 0 && !g_wl_xdg_wm) {
                    g_wl_xdg_wm = g_wl_next_id++;
                    wl_bind_global(reg_id, name, "xdg_wm_base", 1, g_wl_xdg_wm);
                } else if (strcmp(iface, "wl_seat") == 0 && !g_wl_seat) {
                    g_wl_seat = g_wl_next_id++;
                    wl_bind_global(reg_id, name, "wl_seat", 5, g_wl_seat);
                }
            }
        }
    }

    if (!g_wl_compositor || !g_wl_shm || !g_wl_xdg_wm) {
        close(g_fd);
        g_fd = -1;
        return 0;
    }

    g_win_w = width > 64 ? width : 1120;
    g_win_h = height > 64 ? height : 760;
    g_backend = 2;

    g_wl_surface  = g_wl_next_id++;
    g_wl_xdg_surf = g_wl_next_id++;
    g_wl_toplevel = g_wl_next_id++;
    wl_send_msg(g_wl_compositor, 0 /* create_surface */, &g_wl_surface, 1, -1);
    uint32_t xs_args[2] = { g_wl_xdg_surf, g_wl_surface };
    wl_send_msg(g_wl_xdg_wm, 2 /* get_xdg_surface */, xs_args, 2, -1);
    wl_send_msg(g_wl_xdg_surf, 1 /* get_toplevel */, &g_wl_toplevel, 1, -1);
    wl_set_title_str(title && title[0] ? title : "CMeDit");
    if (g_wl_seat) {
        g_wl_ptr = g_wl_next_id++;
        g_wl_kbd = g_wl_next_id++;
        wl_send_msg(g_wl_seat, 0 /* get_pointer */, &g_wl_ptr, 1, -1);
        wl_send_msg(g_wl_seat, 1 /* get_keyboard */, &g_wl_kbd, 1, -1);
    }
    wl_send_msg(g_wl_surface, 6 /* commit */, NULL, 0, -1);
    return 2;
}

static int wl_present(const uint8_t *rgba, int w, int h, const int32_t *areas, int count) {
    const int32_t full[4] = {0,0,w,h};
    /* xdg-shell forbids attaching any buffer before ack_configure. */
    if (!g_wl_configured) return 1;
    size_t frame_sz = (size_t)w * (size_t)h * 4;
    size_t pool_sz  = frame_sz * 2;
    if (w != g_wl_buf_w || h != g_wl_buf_h || !g_wl_shm_map) {
        for (int i = 0; i < 2; i++) {
            if (g_wl_buf_id[i]) {
                wl_send_msg(g_wl_buf_id[i], 0 /* destroy */, NULL, 0, -1);
                g_wl_buf_id[i] = 0;
            }
            g_wl_buf_busy[i] = 0;
            g_missed[i] = 0;
        }
        if (g_wl_pool_id) { wl_send_msg(g_wl_pool_id, 1 /* destroy */, NULL, 0, -1); g_wl_pool_id = 0; }
        if (g_wl_shm_map) { munmap(g_wl_shm_map, g_wl_shm_size); g_wl_shm_map = NULL; }
        if (g_wl_shm_fd >= 0) { close(g_wl_shm_fd); g_wl_shm_fd = -1; }
        g_wl_shm_fd = wl_create_memfd(pool_sz);
        if (g_wl_shm_fd < 0) return -1;
        g_wl_shm_map = (uint8_t *)mmap(NULL, pool_sz, PROT_READ | PROT_WRITE, MAP_SHARED, g_wl_shm_fd, 0);
        if (g_wl_shm_map == MAP_FAILED) { g_wl_shm_map = NULL; close(g_wl_shm_fd); g_wl_shm_fd = -1; return -1; }
        g_wl_shm_size = pool_sz;
        g_wl_pool_id = g_wl_next_id++;
        uint32_t pool_args[2] = { g_wl_pool_id, (uint32_t)pool_sz };
        wl_send_msg(g_wl_shm, 0 /* create_pool */, pool_args, 2, g_wl_shm_fd);
        for (int i = 0; i < 2; i++) {
            g_wl_buf_id[i] = g_wl_next_id++;
            uint32_t buf_args[6] = {
                g_wl_buf_id[i], (uint32_t)(i * frame_sz),
                (uint32_t)w, (uint32_t)h, (uint32_t)(w * 4), 1 /* XRGB8888 */
            };
            wl_send_msg(g_wl_pool_id, 0 /* create_buffer */, buf_args, 6, -1);
        }
        g_wl_buf_w = w;
        g_wl_buf_h = h;
        areas = full;
        count = 1;
    }

    /* Never write into a buffer the compositor is still displaying.
     * The driver coalesces damage until wl_buffer.release. */
    if (g_wl_buf_busy[0] && g_wl_buf_busy[1]) return 1;
    int idx = g_wl_buf_busy[0] ? 1 : 0;
    int other = 1 - idx;

    uint8_t *buf = g_wl_shm_map + (size_t)idx * frame_sz;
    for (int i = 0; i < g_missed[idx]; ++i) {
        const int32_t *v = g_dirty[idx][i];
        convert_rect_rgba_to_bgrx(rgba, buf, w, v[0], v[1], v[2], v[3]);
    }
    g_missed[idx] = 0;
    for (int i = 0; i < count; ++i) {
        const int32_t *v = areas + 4 * i;
        convert_rect_rgba_to_bgrx(rgba, buf, w, v[0], v[1], v[2], v[3]);
    }
    if (count + g_missed[other] > MAX_RECTS) {
        g_missed[other] = 1;
        memcpy(g_dirty[other][0], full, sizeof(full));
    } else {
        memcpy(&g_dirty[other][g_missed[other]], areas, sizeof(full) * count);
        g_missed[other] += count;
    }
    g_wl_buf_busy[idx] = 1;
    uint32_t att[3] = { g_wl_buf_id[idx], 0, 0 };
    if (wl_send_msg(g_wl_surface, 1 /* attach */, att, 3, -1) < 0) return -1;
    for (int i = 0; i < count; ++i) {
        uint32_t dmg[4];
        memcpy(dmg, areas + 4 * i, sizeof(dmg));
        if (wl_send_msg(g_wl_surface, 9 /* damage_buffer */, dmg, 4, -1) < 0) return -1;
    }
    return wl_send_msg(g_wl_surface, 6 /* commit */, NULL, 0, -1);
}

static int wl_poll_event(int timeout_ms, CmeditGuiEvent *ev) {
    memset(ev, 0, sizeof(*ev));
    for (;;) {
        uint32_t hdr[2];
        int r = read_exact(g_fd, hdr, 8, timeout_ms);
        if (r <= 0) return r;
        timeout_ms = 0;
        uint32_t obj = hdr[0];
        uint16_t op  = (uint16_t)(hdr[1] & 0xFFFF);
        uint16_t sz  = (uint16_t)(hdr[1] >> 16);
        size_t pay   = sz >= 8 ? (size_t)(sz - 8) : 0;
        uint8_t body[512];
        if (pay > sizeof(body)) {
            uint8_t skip[128];
            while (pay > 0) {
                size_t c = pay < sizeof(skip) ? pay : sizeof(skip);
                if (read_exact(g_fd, skip, c, 500) <= 0) return -1;
                pay -= c;
            }
            continue;
        }
        if (pay > 0 && read_exact(g_fd, body, pay, 500) <= 0) return -1;

        if ((obj == g_wl_buf_id[0] || obj == g_wl_buf_id[1]) && op == 0) { /* wl_buffer.release */
            if (obj == g_wl_buf_id[0]) g_wl_buf_busy[0] = 0;
            if (obj == g_wl_buf_id[1]) g_wl_buf_busy[1] = 0;
            continue;
        }
        if (obj == g_wl_xdg_wm && op == 0 && pay >= 4) { /* ping -> pong */
            uint32_t serial = rd32(body);
            wl_send_msg(g_wl_xdg_wm, 3 /* pong */, &serial, 1, -1);
            continue;
        }
        if (obj == g_wl_xdg_surf && op == 0 && pay >= 4) { /* configure -> ack */
            uint32_t serial = rd32(body);
            wl_send_msg(g_wl_xdg_surf, 4 /* ack_configure */, &serial, 1, -1);
            g_wl_configured = 1;
            ev->kind = GUI_EV_EXPOSE;
            return 1;
        }
        if (obj == g_wl_toplevel && op == 0 && pay >= 8) { /* toplevel.configure */
            int nw = (int)rd32(body);
            int nh = (int)rd32(body + 4);
            if (nw > 0 && nh > 0 && (nw != g_win_w || nh != g_win_h)) {
                g_win_w = nw;
                g_win_h = nh;
                ev->kind = GUI_EV_RESIZE;
                ev->a = nw;
                ev->b = nh;
                return 1;
            }
            continue;
        }
        if (obj == g_wl_toplevel && op == 1) { /* close */
            ev->kind = GUI_EV_CLOSE;
            return 1;
        }
        if (obj == g_wl_kbd && op == 4 && pay >= 16) { /* modifiers */
            uint32_t dep = rd32(body + 4);
            g_wl_mods = 0;
            if (dep & 0x01) g_wl_mods |= GUI_MOD_SHIFT;
            if (dep & 0x04) g_wl_mods |= GUI_MOD_CTRL;
            if (dep & 0x08) g_wl_mods |= GUI_MOD_ALT;
            continue;
        }
        if (obj == g_wl_kbd && op == 3 && pay >= 16) { /* key */
            uint32_t kc = rd32(body + 8);
            uint32_t st = rd32(body + 12);
            if (st == 1) {
                int32_t gk = evdev_to_gui(kc, (g_wl_mods & GUI_MOD_SHIFT) != 0);
                if (gk >= 0) {
                    ev->kind = GUI_EV_KEY;
                    ev->a = gk;
                    ev->mods = g_wl_mods;
                    return 1;
                }
            }
            continue;
        }
        if (obj == g_wl_ptr && op == 0 && pay >= 16) { /* enter */
            g_wl_ptr_x = (int32_t)rd32(body + 8) >> 8;
            g_wl_ptr_y = (int32_t)rd32(body + 12) >> 8;
            continue;
        }
        if (obj == g_wl_ptr && op == 2 && pay >= 12) { /* motion */
            g_wl_ptr_x = (int32_t)rd32(body + 4) >> 8; /* wl_fixed_t 24.8 */
            g_wl_ptr_y = (int32_t)rd32(body + 8) >> 8;
            {
                ev->kind = GUI_EV_MOUSE_MOVE;
                ev->a = g_wl_btn_down;
                ev->b = g_wl_ptr_x;
                ev->c = g_wl_ptr_y;
                ev->mods = g_wl_mods;
                return 1;
            }
            continue;
        }
        if (obj == g_wl_ptr && op == 3 && pay >= 16) { /* button */
            uint32_t btn = rd32(body + 8);
            uint32_t st  = rd32(body + 12);
            int b = (btn == 0x110) ? 1 : (btn == 0x112) ? 2 : (btn == 0x111) ? 3 : 0;
            if (b > 0) {
                g_wl_btn_down = (st == 1) ? b : 0;
                ev->kind = GUI_EV_MOUSE_BTN;
                ev->a = b;
                ev->b = (st == 1) ? 1 : 0;
                ev->c = ((int32_t)(uint16_t)g_wl_ptr_x) | (int32_t)((uint32_t)(uint16_t)g_wl_ptr_y << 16);
                ev->mods = g_wl_mods;
                return 1;
            }
            continue;
        }
        if (obj == g_wl_ptr && op == 4 && pay >= 12) { /* axis (wheel) */
            uint32_t axis = rd32(body + 4);
            int32_t val   = (int32_t)rd32(body + 8);
            if (axis <= 1 && val != 0) {
                ev->kind = GUI_EV_MOUSE_WHL;
                ev->a = (val < 0 ? 1 : -1) * (axis == 0 ? 1 : 2);
                ev->b = g_wl_ptr_x;
                ev->c = g_wl_ptr_y;
                ev->mods = g_wl_mods;
                return 1;
            }
            continue;
        }
    }
}

/* ========================================================================
 * Public C API
 * ======================================================================== */

int cmedit_gui_open(int width, int height, const char *title) {
    if (g_backend != 0) return g_backend;
    /* Try Wayland first when WAYLAND_DISPLAY is set, else X11 via DISPLAY. */
    if (wl_open(width, height, title)) return 2;
    if (x11_open(width, height, title)) return 1;
    return 0;
}

void cmedit_gui_close(void) {
    if (g_backend == 1) {
        x11_shm_free();
        g_x_shm_opcode = 0;
        g_x_shm_seg = 0;
        g_x_evq_head = g_x_evq_tail = 0;
    }
    if (g_backend == 2) {
        if (g_wl_shm_map) { munmap(g_wl_shm_map, g_wl_shm_size); g_wl_shm_map = NULL; }
        if (g_wl_shm_fd >= 0) { close(g_wl_shm_fd); g_wl_shm_fd = -1; }
        g_wl_buf_id[0] = g_wl_buf_id[1] = g_wl_pool_id = 0;
        g_wl_buf_busy[0] = g_wl_buf_busy[1] = 0;
        g_missed[0] = g_missed[1] = 0;
        g_wl_buf_w = g_wl_buf_h = 0;
    }
    if (g_fd >= 0) { close(g_fd); g_fd = -1; }
    free(g_x_keymap);
    g_x_keymap = NULL;
    g_x_keymap_len = 0;
    free(g_conv_buf);
    g_conv_buf = NULL;
    g_conv_cap = 0;
    g_backend = 0;
}

int cmedit_gui_fd(void) { return g_fd; }

void cmedit_gui_get_size(int *w, int *h) {
    if (w) *w = g_win_w;
    if (h) *h = g_win_h;
}

void cmedit_gui_set_title(const char *title) {
    if (!title || g_fd < 0) return;
    if (g_backend == 1 && g_x_win) {
        x11_change_prop(g_x_win, 39, 31, 8, title, strlen(title));
        if (g_x_atom_net_wm_name && g_x_atom_utf8) {
            x11_change_prop(g_x_win, g_x_atom_net_wm_name, g_x_atom_utf8, 8, title, strlen(title));
        }
    } else if (g_backend == 2) {
        wl_set_title_str(title);
    }
}

int cmedit_gui_present_damage(const uint8_t *rgba, int w, int h, const int32_t *areas, int count) {
    if (g_fd < 0 || !rgba || !areas || w <= 0 || h <= 0 || count < 1 || count > MAX_RECTS)
        return -1;
    if (g_backend == 2) return wl_present(rgba, w, h, areas, count);
    if (g_backend != 1) return -1;
    for (int i = 0; i < count; ++i) {
        const int32_t *v = areas + i * 4;
        if (x11_present_rect(rgba,w,h,v[0],v[1],v[2],v[3]) != 0) return -1;
    }
    return 0;
}

int cmedit_gui_poll_event(int timeout_ms, CmeditGuiEvent *ev) {
    if (g_backend == 1) return x11_poll_event(timeout_ms, ev);
    if (g_backend == 2) return wl_poll_event(timeout_ms, ev);
    return -1;
}
