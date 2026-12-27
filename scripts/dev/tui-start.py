"""Start a command in a real pseudo-terminal and check that the TUI draws (macOS, Linux).

Cach chay: python3 scripts/dev/tui-start.py ~/.opentrading/bin/ot

Passes when it draws OpenTrading's name in the alternate screen, shows what is typed, and ends by itself after
ctrl+c twice. A crash, an exit or an empty screen within the time limit fails. No key is needed.

It reads all the time: the TUI draws while it waits, and macOS does not let a process end, not even a killed one,
while the terminal holds output that nobody read.
"""

import fcntl
import os
import pty
import re
import select
import signal
import struct
import sys
import termios
import time

LIMIT = 30
pid, fd = pty.fork()
if pid == 0:
    os.environ.update(TERM="xterm-256color", COLORTERM="truecolor", OPENTRADING_DISABLE_UPDATE_CHECK="1")
    os.execvp(sys.argv[1], sys.argv[1:])
fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 120, 0, 0))

out = b""
status = None


def shown():
    """Text without escape sequences: a name may be drawn cell by cell with colours between."""
    return re.sub(rb"\x1b(\[[0-?]*[ -/]*[@-~]|[\]P_].*?(\x07|\x1b\\)|[=>()][A-Z0-9]?)", b"", out, flags=re.S)


def read_until(done, seconds):
    """Reads what comes until `done()` or the time is over; notes when the process ends."""
    global out, status
    end = time.time() + seconds
    while time.time() < end:
        if select.select([fd], [], [], 0.1)[0]:
            try:
                out += os.read(fd, 65536)
            except OSError:
                pass
        if status is None:
            ended, code = os.waitpid(pid, os.WNOHANG)
            status = code if ended else None
        if done() or status is not None:
            break
    return bool(done())


drawn = read_until(lambda: b"\x1b[?1049h" in out and b"opentrading" in shown().lower(), LIMIT)
read_until(lambda: False, 2)
alive = status is None
typed = left = False
if alive:
    out = b""
    os.write(fd, b"zqxj")
    typed = read_until(lambda: b"zqxj" in shown(), 10)
    # The first empties the box, the next two leave.
    for _ in range(3):
        if status is None:
            os.write(fd, b"\x03")
            read_until(lambda: False, 0.7)
    read_until(lambda: False, 10)
    left = status == 0
if status is None:
    os.kill(pid, signal.SIGKILL)
    read_until(lambda: False, 10)
print(f"drawn={drawn} alive={alive} typed={typed} left={left} status={status} bytes={len(out)}")
if not (drawn and alive and typed and left):
    sys.stdout.flush()
    sys.stdout.buffer.write(out[-3000:])
    sys.exit(1)
