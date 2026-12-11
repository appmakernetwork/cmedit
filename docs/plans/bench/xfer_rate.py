"""Upload throughput and Esc latency of file transfer (plan 0051, "Speed").

Plays the terminal's side of kitty's OSC 5113 receive session as fast as
the pty takes it (select on writability, the data generated as it goes, as
kitty's file_transmission.py does), against the real ./cmedit, either
directly on a pty or through ssh to a private sshd on 127.0.0.1 (throwaway
keys, `-F none`, nothing in ~/.ssh read or written).

  python3 xfer_rate.py [--ssh] [--mb N] [--esc-at MB] [--runs K]

The upload is started by a bracketed paste of a path that does not exist
here (the folder view's drop offer), confirmed with Enter. Reports MB/s from
the first data byte written to the editor's `finish`; with --esc-at, an Esc
is written into the stream after that many MB (as kitty queues a key behind
the data it has already written) and the time to the editor's `cancel` is
reported instead.

Scratch goes under ~/.cache/cmedit-work/p49/rate (/tmp is RAM); the
uploaded file is removed after each run.
"""

import base64
import fcntl
import os
import select
import shutil
import signal
import struct
import subprocess
import sys
import termios
import time

HERE = os.path.dirname(os.path.abspath(__file__))
BINARY = os.environ.get("CMEDIT_BIN") or os.path.abspath(os.path.join(HERE, "..", "..", "..", "cmedit"))
WORK = os.path.expanduser("~/.cache/cmedit-work/p49/rate")
OSC = b"\x1b]5113;"
ST = b"\x1b\\"
PROBE = b"\x1b_Gi=31"
REPLY = (b"\x1bP>|kitty(0.51.1)\x1b\\" + b"\x1b_Gi=31;OK\x1b\\" + b"\x1b[6;16;8t"
         + b"\x1b[?62;22c")
VPATH = "/nonexistent-remote/big.bin"   # the terminal's name for the file
PORT = 22990


def b64(b):
    return base64.standard_b64encode(b).rstrip(b"=")


def unb64(v):
    return base64.standard_b64decode(v + b"=" * (-len(v) % 4))


def osc(**kv):
    parts = []
    for k, v in kv.items():
        if k in ("n", "st", "d"):
            v = b64(v if isinstance(v, bytes) else v.encode())
        else:
            v = str(v).encode()
        parts.append(k.encode() + b"=" + v)
    return OSC + b";".join(parts) + ST


def parse(payload):
    c = {}
    for part in payload.split(b";"):
        k, _, v = part.partition(b"=")
        c[k.decode()] = unb64(v) if k in (b"n", b"st", b"d") else v
    return c


# ------------------------------------------------------------------ sshd

def sshd_setup():
    d = os.path.join(WORK, "ssh")
    os.makedirs(d, exist_ok=True)
    for name in ("host", "user"):
        if not os.path.exists(os.path.join(d, name)):
            subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", os.path.join(d, name)], check=True)
    shutil.copy(os.path.join(d, "user.pub"), os.path.join(d, "authorized_keys"))
    os.chmod(os.path.join(d, "authorized_keys"), 0o600)
    cfg = os.path.join(d, "sshd_config")
    with open(cfg, "w") as f:
        f.write("Port %d\nListenAddress 127.0.0.1\nHostKey %s\nAuthorizedKeysFile %s\n"
                "PidFile %s\nUsePAM no\nStrictModes no\nPasswordAuthentication no\n"
                "KbdInteractiveAuthentication no\nPermitTTY yes\nAcceptEnv NONE\n"
                % (PORT, os.path.join(d, "host"), os.path.join(d, "authorized_keys"),
                   os.path.join(d, "sshd.pid")))
    p = subprocess.Popen(["/usr/sbin/sshd", "-D", "-e", "-f", cfg],
                         stdout=subprocess.DEVNULL, stderr=open(os.path.join(d, "sshd.log"), "w"))
    time.sleep(0.5)
    return p, d


WRAP = os.environ.get("XFER_WRAP", "").split()   # e.g. a logging pty relay to measure


def ssh_argv(d, env, args):
    remote = " ".join("%s=%s" % (k, v) for k, v in env.items()) + " " + " ".join(WRAP + [BINARY] + args)
    return ["ssh", "-F", "none", "-tt", "-p", str(PORT), "-i", os.path.join(d, "user"),
            "-o", "IdentitiesOnly=yes", "-o", "StrictHostKeyChecking=no",
            "-o", "UserKnownHostsFile=/dev/null", "-o", "LogLevel=ERROR",
            "127.0.0.1", "exec env " + remote]


# ------------------------------------------------------------------ run

def run(mb, use_ssh, ssh_dir, esc_at):
    home = os.path.join(WORK, "home")
    shutil.rmtree(home, ignore_errors=True)
    proj = os.path.join(home, "proj")
    os.makedirs(proj)
    os.makedirs(os.path.join(home, ".config", "cmedit"), exist_ok=True)
    with open(os.path.join(home, ".config", "cmedit", "config"), "w") as f:
        f.write("folder-font = terminal\nrestore-session = false\njournal = false\n")
    env = {"HOME": home, "XDG_CONFIG_HOME": home + "/.config", "XDG_CACHE_HOME": home + "/.cache",
           "XDG_DATA_HOME": home + "/.local/share", "XDG_STATE_HOME": home + "/.local/state",
           "TERM": "xterm-256color"}
    size = mb * 1024 * 1024
    block = os.urandom(1 << 20)                       # incompressible, repeated

    pid, fd = os.forkpty()
    if pid == 0:
        if use_ssh:
            e = {k: v for k, v in os.environ.items() if k != "SSH_AUTH_SOCK"}
            argv = ssh_argv(ssh_dir, env, [proj])
            os.execvpe(argv[0], argv, e)
        e = dict(os.environ)
        e.update(env)
        e.pop("XDG_RUNTIME_DIR", None)
        os.execvpe((WRAP + [BINARY])[0], WRAP + [BINARY, proj], e)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 120, 960, 1280))
    fl = fcntl.fcntl(fd, fcntl.F_GETFL)
    fcntl.fcntl(fd, fcntl.F_SETFL, fl | os.O_NONBLOCK)

    raw = bytearray()          # everything the editor wrote (OSC 5113 cut out)
    pend = b""
    out = bytearray()
    state = {"probed": False, "sid": None, "fid": None, "gen": None, "t0": None,
             "t_end": None, "t_finish": None, "t_cancel": None, "t_esc": None,
             "sent": 0, "listed": False, "offer": False, "spec": None, "esc_done": False}

    def gen_data(sid, fid):
        off = 0
        while off < size:
            n = min(4096, size - off)
            j = off % (1 << 20)
            chunk = (block[j:j + n] if j + n <= len(block) else (block[j:] + block[:n - (len(block) - j)]))
            off += n
            yield osc(ac="end_data" if off >= size else "data", id=sid, fid=fid, d=chunk), n

    def command(c):
        ac = c.get("ac", b"").decode()
        sid = c.get("id", b"").decode()
        now = time.monotonic()
        if ac == "receive":
            state["sid"] = sid
            out.extend(osc(ac="status", id=sid, st="OK"))
        elif ac == "file" and not state["listed"]:
            state["spec"] = c.get("fid", b"").decode()
            state["listed"] = True
            out.extend(osc(ac="file", id=sid, fid=state["spec"], st="1", n=VPATH, ft="regular",
                           sz=size, mod=time.time_ns(), prm=0o644))
            out.extend(osc(ac="status", id=sid, st="OK", n="/nonexistent-remote"))
        elif ac == "file":
            state["fid"] = c.get("fid", b"").decode()
            state["gen"] = gen_data(sid, state["fid"])
            state["t0"] = now
        elif ac == "finish":
            state["t_finish"] = now
        elif ac == "cancel":
            state["t_cancel"] = now
            state["gen"] = None
            out.extend(osc(ac="status", id=sid, st="CANCELED"))

    def feed(data):
        nonlocal pend
        buf = pend + data
        i = 0
        while True:
            j = buf.find(OSC, i)
            if j < 0:
                keep = 0
                for k in range(1, len(OSC)):
                    if buf.endswith(OSC[:k]):
                        keep = k
                raw.extend(buf[i:len(buf) - keep])
                pend = buf[len(buf) - keep:] if keep else b""
                return
            raw.extend(buf[i:j])
            e = buf.find(ST, j)
            if e < 0:
                pend = buf[j:]
                return
            command(parse(buf[j + len(OSC):e]))
            i = e + 2

    deadline = time.monotonic() + 60 + mb / 2
    done = False
    while time.monotonic() < deadline and not done:
        # keep up to 256 KiB queued, generated as the pty takes it
        while state["gen"] is not None and len(out) < 262144:
            try:
                msg, n = next(state["gen"])
            except StopIteration:
                state["gen"] = None
                state["t_end"] = time.monotonic()
                break
            out.extend(msg)
            state["sent"] += n
            if esc_at is not None and not state["esc_done"] and state["sent"] >= esc_at * 1024 * 1024:
                out.extend(b"\x1b")         # the key, queued behind the data
                state["esc_done"] = True
                state["t_esc"] = time.monotonic()
        r, w, _ = select.select([fd], [fd] if out else [], [], 0.05)
        if r:
            try:
                d = os.read(fd, 1 << 20)
            except BlockingIOError:
                d = b""
            except OSError:
                break
            if d:
                feed(d)
        if w and out:
            try:
                k = os.write(fd, out[:65536])
                del out[:k]
            except BlockingIOError:
                pass
        if not state["probed"] and PROBE in raw:
            state["probed"] = True
            out.extend(REPLY)
            settle = time.monotonic() + 2.5
            state["paste_at"] = settle
        if state["probed"] and not state["offer"] and time.monotonic() >= state.get("paste_at", 1e18):
            out.extend(b"\x1b[200~" + VPATH.encode() + b"\x1b[201~")
            state["offer"] = True
            state["enter_at"] = time.monotonic() + 1.0
        if state["offer"] and state.get("enter_at") and time.monotonic() >= state["enter_at"]:
            out.extend(b"\r")
            state["enter_at"] = None
        if state["t_finish"] or state["t_cancel"]:
            done = True
    # the editor's CPU time over the session (direct runs: the child is it)
    cpu = None
    try:
        with open("/proc/%d/stat" % pid) as f:
            fs = f.read().rsplit(")", 1)[1].split()
        cpu = (int(fs[11]) + int(fs[12])) / os.sysconf("SC_CLK_TCK")
    except (OSError, IndexError, ValueError):
        pass
    state["cpu"] = cpu
    # quit
    t_stop = time.monotonic()
    os.write(fd, b"\x11")
    end = time.monotonic() + 5
    while time.monotonic() < end:
        try:
            r, _, _ = select.select([fd], [], [], 0.1)
            if r and not os.read(fd, 65536):
                break
        except OSError:
            break
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    os.waitpid(pid, 0)
    os.close(fd)
    got = os.path.join(proj, "big.bin")
    ok = os.path.exists(got) and os.path.getsize(got) == size
    shutil.rmtree(home, ignore_errors=True)
    if state["t0"] is None:
        print("  no upload started (offer %s, listed %s)" % (state["offer"], state["listed"]))
        print(bytes(raw[-1500:]))
        return None
    if esc_at is not None:
        lat = (state["t_cancel"] - state["t_esc"]) if state["t_cancel"] and state["t_esc"] else None
        print("  esc after %d MB: cancel %s (data written meanwhile %.1f MB)"
              % (esc_at, "%.2f s later" % lat if lat is not None else "never",
                 state["sent"] / 1048576.0))
        return lat
    if not state["t_finish"]:
        print("  no finish (sent %.1f MB in %.1f s)" % (state["sent"] / 1048576.0, t_stop - state["t0"]))
        return None
    dt = state["t_finish"] - state["t0"]
    rate = mb / dt
    print("  %d MB in %.2f s: %.1f MB/s (file %s)%s" % (mb, dt, rate, "ok" if ok else "MISSING/WRONG SIZE",
          ", editor CPU %.2f s in all" % state["cpu"] if state["cpu"] is not None and not use_ssh and not WRAP else ""))
    return rate


def main():
    args = sys.argv[1:]
    use_ssh = "--ssh" in args
    mb = int(args[args.index("--mb") + 1]) if "--mb" in args else 100
    runs = int(args[args.index("--runs") + 1]) if "--runs" in args else 1
    esc_at = int(args[args.index("--esc-at") + 1]) if "--esc-at" in args else None
    os.makedirs(WORK, exist_ok=True)
    sshd = None
    ssh_dir = None
    if use_ssh:
        sshd, ssh_dir = sshd_setup()
    try:
        print("%s, %d MB%s" % ("ssh 127.0.0.1" if use_ssh else "direct pty", mb,
                               ", Esc after %d MB" % esc_at if esc_at is not None else ""))
        res = [run(mb, use_ssh, ssh_dir, esc_at) for _ in range(runs)]
        res = [r for r in res if r is not None]
        if res and esc_at is None:
            print("  best %.1f MB/s, median %.1f MB/s" % (max(res), sorted(res)[len(res) // 2]))
    finally:
        if sshd:
            sshd.terminate()
            sshd.wait()
    return 0


if __name__ == "__main__":
    sys.exit(main())
