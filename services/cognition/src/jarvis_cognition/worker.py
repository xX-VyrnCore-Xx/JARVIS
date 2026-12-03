"""JARVIS cognition worker: speaks the core's line protocol over stdin/stdout. Standard library only.

The core owns state, policy and authorization; this process only proposes. It receives
`TASK <id> <ms> [option]`, `PING`, `REPLY <status>`, `CANCEL <id>` and `EXIT`, and answers with
`READY`, `PONG`, `PROPOSE <task> <tool> <arg>` and `DONE <task> <result>`.

Run it as `python -I -S worker.py [--self-test]`. The `--self-test` flag enables escape-attempt
hooks used by the sandbox tests; production never passes it.
"""

import os
import sys
import threading
import time

_OUT = threading.Lock()


def say(line: str) -> None:
    with _OUT:
        sys.stdout.write(line + "\n")
        sys.stdout.flush()


class State:
    def __init__(self, self_test: bool) -> None:
        self.self_test = self_test
        self.cancelled: set[str] = set()
        self.paused: set[str] = set()
        self.last_reply = "NONE"
        self.lock = threading.Lock()

    def cancel(self, task_id: str) -> None:
        with self.lock:
            self.cancelled.add(task_id)

    def is_cancelled(self, task_id: str) -> bool:
        with self.lock:
            return task_id in self.cancelled

    def set_paused(self, task_id: str, on: bool) -> None:
        with self.lock:
            (self.paused.add if on else self.paused.discard)(task_id)

    def is_paused(self, task_id: str) -> bool:
        with self.lock:
            return task_id in self.paused


def _opts(opt: str) -> dict[str, str]:
    """Options are space separated `name` or `name:value` words."""
    out: dict[str, str] = {}
    for word in opt.split():
        name, _, value = word.partition(":")
        out[name] = value
    return out


def _sleep(state: State, task_id: str, ms: int, progress: bool = False) -> bool:
    """Work for `ms` of unpaused time, in short slices; returns False if the task was cancelled."""
    left = ms / 1000.0
    total = max(left, 0.001)
    said = 0
    while left > 0:
        if state.is_cancelled(task_id):
            return False
        if state.is_paused(task_id):
            time.sleep(0.02)  # paused time does not count as work
            continue
        step = min(0.02, left)
        time.sleep(step)
        left -= step
        pct = int(100 * (total - left) / total)
        if progress and pct // 25 > said:
            said = pct // 25
            say(f"PROGRESS {task_id} {pct} step {said} of 4")
    return not state.is_cancelled(task_id)


def _touch(path: str) -> None:
    try:
        with open(path, "a"):
            pass
    except OSError:
        pass


def _escape(state: State, spec: str) -> str:
    """Self-test hooks: try to do something a confined worker must not be able to do."""
    kind, _, arg = spec.partition(":")
    try:
        if kind == "read":
            with open(arg, "rb") as f:
                return "READ:" + f.read(24).decode("utf-8", "replace")
        if kind == "write":
            with open(arg, "w") as f:
                f.write("x")
            return "WROTE"
        if kind == "connect":
            import socket

            host, _, port = arg.rpartition(":")
            socket.create_connection((host, int(port)), timeout=1).close()
            return "CONNECTED"
        if kind == "exec":
            import subprocess

            subprocess.run([arg], check=True, capture_output=True, timeout=3)
            return "EXECUTED"
        if kind == "env":
            return "ENV:" + ",".join(sorted(k for k in os.environ if k.startswith("JARVIS_")))
    except Exception as e:  # noqa: BLE001 - the point is to report any refusal
        return "denied:" + type(e).__name__
    return "unknown-hook"


def run_task(state: State, task_id: str, ms: int, opt: str) -> None:
    o = _opts(opt)
    if "ran" in o:
        _touch(o["ran"])
    if "burn" in o:  # CPU burner
        end = time.monotonic() + float(o["burn"])
        while time.monotonic() < end and not state.is_cancelled(task_id):
            sum(i * i for i in range(2000))
    if "alloc" in o:  # memory hog: allocate and touch pages
        block = bytearray(int(o["alloc"]) * 1024 * 1024)
        for i in range(0, len(block), 4096):
            block[i] = 1
        _sleep(state, task_id, ms)
        del block
    if "propose" in o or opt.startswith("propose:"):
        spec = opt.split("propose:", 1)[1].split(" ", 1)[0]
        tool, _, arg = spec.partition(":")
        # Forget the answer to the previous proposal: this one's answer is the one to report.
        with state.lock:
            state.last_reply = "NONE"
        say(f"PROPOSE {task_id} {tool} {arg or 'target'}")
    if "garbage" in o:
        for i in range(10):
            say(f"???garbage-{i}")
    if not _sleep(state, task_id, ms, progress="progress" in o):
        if "marker" in o:
            _touch(o["marker"])
        return  # cancelled: no DONE
    if "escape" in o and state.self_test:
        spec = opt.split("escape:", 1)[1].split(" ", 1)[0]
        result = _escape(state, spec)
    elif "propose" in o or opt.startswith("propose:"):
        # The core's answer may arrive after the task's own wait on a busy machine: wait for it (up to
        # five seconds) instead of reporting whatever came last, which could be an earlier proposal's.
        deadline = time.monotonic() + 5.0
        while time.monotonic() < deadline:
            with state.lock:
                if state.last_reply != "NONE":
                    break
            time.sleep(0.01)
        with state.lock:
            result = f"proposed:{state.last_reply}"
    else:
        result = "ok"
    say(f"DONE {task_id} {result}")
    if "dup" in o:
        say(f"DONE {task_id} {result}")


def main(argv: list[str]) -> int:
    state = State(self_test="--self-test" in argv)
    leaks = sum(1 for k in os.environ if k.startswith("JARVIS_"))
    say(f"READY envleaks={leaks}")
    for raw in sys.stdin:
        line = raw.rstrip("\n")
        if line == "PING":
            say("PONG")
        elif line == "EXIT":
            return 0
        elif line.startswith("REPLY "):
            with state.lock:
                state.last_reply = line[6:]
        elif line.startswith("CANCEL "):
            state.cancel(line[7:])
        elif line.startswith("PAUSE "):
            state.set_paused(line[6:], True)
            say(f"PAUSED {line[6:]}")
        elif line.startswith("RESUME "):
            state.set_paused(line[7:], False)
            say(f"RESUMED {line[7:]}")
        elif line.startswith("TASK "):
            parts = line[5:].split(" ", 2)
            task_id = parts[0]
            try:
                ms = int(parts[1]) if len(parts) > 1 else 0
            except ValueError:
                ms = 0
            opt = parts[2] if len(parts) > 2 else ""
            if opt.startswith("freeze:") or " freeze:" in opt:
                marker = opt.split("freeze:", 1)[1].split(" ", 1)[0]
                try:
                    open(marker, "x").close()  # one-shot: hang the whole worker once
                except FileExistsError:
                    pass
                else:
                    while True:
                        time.sleep(3600)
            threading.Thread(target=run_task, args=(state, task_id, ms, opt), daemon=True).start()
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
