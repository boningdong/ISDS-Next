"""Exercise simultaneous resize and keyboard input on a disposable Unix PTY."""

import argparse
import array
import contextlib
import fcntl
import os
from pathlib import Path
import pty
import select
import signal
import subprocess
import tempfile
import termios
import time


def expired(_signal, _frame):
    raise TimeoutError("scope exceeded the 3 s PTY watchdog")


@contextlib.contextmanager
def watchdog():
    # The test process owns this deadline, independent of the scope event loop.
    signal.setitimer(signal.ITIMER_REAL, 3)
    try:
        yield
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)


def read_until(master, output, marker):
    start = len(output)
    while output.find(marker, start) < 0:
        output.extend(os.read(master, 4096))


def resize(child, slave, rows, cols):
    termios.tcsetwinsize(slave, (rows, cols))
    # The child is in a separate session without a controlling terminal.
    child.send_signal(signal.SIGWINCH)


def check_key(master, slave, child, output, key):
    resize(child, slave, 80, 250)
    # Stop draining the large repaint while queuing the second resize and key.
    # Ratatui clears the fixed viewport from its top-left cell.
    read_until(master, output, b"\x1b[J")
    resize(child, slave, 16, 60)
    # Let the signal handler queue the resize first while the terminal is
    # still backpressuring the large paint. Both inputs must survive.
    time.sleep(0.005)
    os.write(master, key)
    if key == b"=":
        read_until(master, output, b"Resize to at least")
        pending = array.array("i", [0])
        while True:
            fcntl.ioctl(slave, termios.FIONREAD, pending, True)
            if not pending[0]:
                break
            if select.select([master], [], [], 0.01)[0]:
                output.extend(os.read(master, 65536))
        resize(child, slave, 30, 120)
        # One step changes 200 to 500; a duplicate would show 1000.
        read_until(master, output, "500 µs".encode())
        os.write(master, b"q")
    read_until(master, output, b"End shared session?")
    os.write(master, b"Y")


def trial(binary, master, slave, key):
    termios.tcsetwinsize(slave, (30, 120))
    initial = termios.tcgetattr(slave)
    output = bytearray()
    with subprocess.Popen(
        [binary, "scope", "--simulate"],
        stdin=slave, stdout=slave, stderr=subprocess.PIPE, start_new_session=True,
    ) as child:
        try:
            with watchdog():
                read_until(master, output, b"Freeze")
                # Drain the first paint and a few incremental updates before
                # leaving the resize repaint queued on the master.
                until = time.monotonic() + 0.12
                while select.select([master], [], [], max(0, until - time.monotonic()))[0]:
                    output.extend(os.read(master, 65536))
            start = time.monotonic()
            with watchdog():
                check_key(master, slave, child, output, key)
                while child.poll() is None or select.select([master], [], [], 0)[0]:
                    if select.select([master], [], [], 0.01)[0]:
                        output.extend(os.read(master, 65536))
                if child.returncode:
                    raise RuntimeError(child.stderr.read().decode())
        except TimeoutError:
            print(repr(output[-500:]))
            raise
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
                termios.tcsetattr(slave, termios.TCSANOW, initial)
    # macOS clears the transient PENDIN flag on the next readiness check.
    select.select([slave], [], [], 0)
    if termios.tcgetattr(slave) != initial:
        raise AssertionError("terminal settings changed")
    cleanup = output.rfind(b"\x1b[0m")
    if not (0 < cleanup < output.rfind(b"\x1b[?1049l") < output.rfind(b"\x1b[?25h")):
        raise AssertionError("terminal styles, screen or cursor not restored")
    return time.monotonic() - start


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--rounds", type=int, default=10)
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("rounds must be positive")
    binary = args.binary.resolve(strict=True)
    signal.signal(signal.SIGALRM, expired)
    with tempfile.TemporaryDirectory() as home:
        home = str(Path(home).resolve())
        os.environ.update(HOME=home, TERM="xterm-256color")
        os.environ.pop("NO_COLOR", None)
        os.chdir(home)
        master, slave = pty.openpty()
        try:
            for i in range(args.rounds):
                for key in (b"q", b"\x03", b"="):
                    print(f"round {i+1} key {key!r}", end=" ", flush=True)
                    elapsed = trial(binary, master, slave, key)
                    print(f"restored in {elapsed:.3f} s", flush=True)
        finally:
            os.close(master)
            os.close(slave)
        if os.listdir(home) != [".isds"] or os.listdir(Path(home) / ".isds") != ["simulator.lock"]:
            raise AssertionError("scope created files")


if __name__ == "__main__":
    main()
