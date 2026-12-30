"""Optional local OpenSSH link for the PTY comparison.

An unprivileged sshd -i in a network namespace only sees a pipe, disposable
credentials, a synthetic login and a throwaway document directory. Shape
the encrypted stream in each direction. No TCP listener or real account.
"""
from collections import deque
import os
from pathlib import Path
import re
import select
import shlex
import shutil
import subprocess
import time

READY = "Picture benchmark ready"
SSHD = "/usr/sbin/sshd"
CONFIG = """HostKey /host
PidFile none
Compression yes
UsePAM no
UseDNS no
PermitUserRC no
PermitUserEnvironment no
PrintMotd no
PrintLastLog no
DisableForwarding yes
AllowUsers cmbench
PasswordAuthentication no
KbdInteractiveAuthentication no
AuthenticationMethods publickey
AuthorizedKeysFile /client.pub
StrictModes yes
LogLevel ERROR
"""


class Link:
    def __init__(self, root, mbps, rtt, compress=False):
        if os.getuid() == 0:
            raise ValueError("run the isolated OpenSSH test as an ordinary user")
        self.root = root.resolve()
        self.mbps, self.rtt = mbps, rtt
        self.compress = compress
        self.negotiated = None
        root.mkdir(mode=0o700)
        for name in ("host", "client"):
            subprocess.run(["ssh-keygen", "-t", "ed25519", "-N", "", "-C", "", "-q",
                            "-f", root/name], stdin=subprocess.DEVNULL, check=True)
        (root/"known").write_text("cmbench.invalid " + (root/"host.pub").read_text())
        (root/"passwd").write_text("root:x:0:0::/root:/bin/sh\nsshd:x:200:200::/run/sshd:/bin/false\n"
                                   f"cmbench:x:{os.getuid()}:{os.getgid()}::/job:/bin/sh\n")
        (root/"group").write_text(f"root:x:0:\nsshd:x:200:\ncmbench:x:{os.getgid()}:\n")
        (root/"config").write_text(CONFIG)

    def start(self, folder, launcher, args):
        """Start the display clock when submitting a command on an authenticated link."""
        import pty_session as pty
        remote = ["env", "LC_ALL=C.UTF-8", "TZ=UTC", "XDG_CACHE_HOME=/job/cache",
                  "XDG_CONFIG_HOME=/job/config", "XDG_DATA_HOME=/job/share",
                  "XDG_STATE_HOME=/job/state", "GSETTINGS_BACKEND=memory"]
        libs = libraries()
        if libs:
            remote.append("LD_LIBRARY_PATH=" + ":".join(f"/extra/{i}" for i in range(len(libs))))
        remote += ["/measure", "/program", *args[1:]]
        gate = f"printf '{READY}\\n' && IFS= read -r line && exec " + shlex.join(remote)
        # ProxyCommand itself runs under /bin/sh. Pass paths in the environment,
        # including when the checkout contains shell metacharacters.
        env = dict(SHELL="/bin/sh", CM_SSH_ROOT=str(self.root), CM_SSH_EXE=args[0],
                   CM_SSH_MEASURE=str(launcher), CM_SSH_SCRIPT=str(Path(__file__).resolve()),
                   CM_SSH_RATE=str(self.mbps), CM_SSH_RTT=str(self.rtt))
        log = Path(folder)/"link.log"
        opts = ["IdentityAgent=none", "IdentitiesOnly=yes", "ForwardAgent=no",
                "Compression=yes" if self.compress else "Compression=no",
                "StrictHostKeyChecking=yes", "UpdateHostKeys=no", "BatchMode=yes",
                f'UserKnownHostsFile="{self.root}/known"', "GlobalKnownHostsFile=/dev/null",
                'ProxyCommand=/usr/bin/python3 -I "$CM_SSH_SCRIPT"']
        cmd = ["-F", "/dev/null", "-i", str(self.root/"client"), "-tt", "-v", "-E", str(log),
               *[piece for opt in opts for piece in ("-o", opt)], "cmbench@cmbench.invalid", gate]
        pty.BINARY = shutil.which("ssh")
        child = pty.Session(folder, cmd, rows=40, cols=120, cell=(8, 16), extra_env=env)
        try:
            if not child.wait_screen(READY, 10):
                raise ValueError(f"no ssh session {bytes(child.received[-320:])!r}")
            negotiation = re.search(r"kex: server->client cipher: (\S+) .*compression: (\S+)",
                                    log.read_text(errors="replace"))
            if not negotiation or negotiation[2].startswith("zlib") != self.compress:
                raise ValueError("OpenSSH did not confirm the requested compression")
            settings = dict(cipher=negotiation[1], compression=negotiation[2])
            if self.negotiated is not None and self.negotiated != settings:
                raise ValueError("OpenSSH negotiated different settings between trials")
            self.negotiated = settings
            child.received.clear()
            start = time.perf_counter_ns()
            child.send(b"\r")
            return start, child
        except BaseException:
            child.close()
            raise


def libraries():
    return [p for p in os.environ.get("LD_LIBRARY_PATH", "").split(":")
            if p and Path(p).is_absolute() and Path(p).is_dir()]


def daemon():
    root = Path(os.environ["CM_SSH_ROOT"])
    cmd = ["bwrap", "--unshare-net", "--unshare-pid", "--die-with-parent",
           "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin",
           "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
           "--ro-bind", root/"passwd", "/etc/passwd", "--ro-bind", root/"group", "/etc/group",
           "--ro-bind", "/etc/ld.so.cache", "/etc/ld.so.cache", "--ro-bind", "/etc/fonts", "/etc/fonts",
           "--ro-bind-try", "/etc/alternatives", "/etc/alternatives",
           "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "--dir", "/run/sshd",
           "--ro-bind", root/"host", "/host", "--ro-bind", root/"client.pub", "/client.pub",
           "--ro-bind", root/"config", "/config", "--bind", Path.cwd(), "/job",
           "--ro-bind", os.environ["CM_SSH_EXE"], "/program",
           "--ro-bind", os.environ["CM_SSH_MEASURE"], "/measure"]
    for i, directory in enumerate(libraries()):
        cmd += ["--ro-bind", directory, f"/extra/{i}"]
    cmd += ["--clearenv", "--setenv", "PATH", "/usr/bin", "--chdir", "/job",
            SSHD, "-i", "-e", "-f", "/config"]
    # Keep daemon diagnostics out of the terminal byte stream. The
    # benchmark tool's own stderr still travels through the remote PTY.
    with (root/"server.log").open("ab") as log:
        return subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log, bufsize=0)


def relay(process, mbps, rtt):
    """Independent serialization queues plus one-way delay, at most 256 KiB each."""
    routes = {0:process.stdin.fileno(), process.stdout.fileno():1}
    queues = {fd:deque() for fd in routes.values()}
    due = dict.fromkeys(queues, 0)
    delay = round(rtt*500_000)
    deadline = time.monotonic()+45
    while time.monotonic() < deadline:
        now = time.monotonic_ns()
        inputs = [k for k, v in routes.items() if len(queues[v]) < 64]
        outputs = [fd for fd, q in queues.items() if q and q[0][0] <= now]
        future = [q[0][0] for q in queues.values() if q and q[0][0] > now]
        timeout = min([.2]+[(t-now)/1e9 for t in future])
        read, write, _ = select.select(inputs, outputs, [], timeout)
        for fd in write:
            at, block = queues[fd].popleft()
            sent = os.write(fd, block)
            if sent < len(block):
                queues[fd].appendleft((at, block[sent:]))
        for fd in read:
            data = os.read(fd, 4096)
            if not data:
                routes.pop(fd)
                continue
            dst = routes[fd]
            due[dst] = max(time.monotonic_ns(), due[dst]) + round(len(data)*8000/mbps)
            queues[dst].append((due[dst]+delay, data))
        if process.stdout.fileno() not in routes and not queues[1]:
            return
        if 0 not in routes and not queues[process.stdin.fileno()]:
            return
    raise TimeoutError("OpenSSH relay did not finish")


if __name__ == "__main__":
    server = daemon()
    try:
        relay(server, float(os.environ["CM_SSH_RATE"]), float(os.environ["CM_SSH_RTT"]))
    except BrokenPipeError:
        pass
    finally:
        server.stdin.close()
        server.stdout.close()
        try:
            server.wait(timeout=2)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait()
