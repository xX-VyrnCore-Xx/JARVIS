import os
import select
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

WORKER = Path(__file__).resolve().parents[1] / "src" / "jarvis_cognition" / "worker.py"


class Worker:
    def __init__(self, *flags: str, env: dict[str, str] | None = None) -> None:
        self.p = subprocess.Popen(
            [sys.executable, "-I", "-S", str(WORKER), *flags],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
            env=env if env is not None else {},
        )
        self.first = self.p.stdout.readline().strip()

    def send(self, line: str) -> None:
        self.p.stdin.write(line + "\n")
        self.p.stdin.flush()

    def read(self) -> str:
        return self.p.stdout.readline().strip()

    def close(self) -> None:
        self.send("EXIT")
        self.p.wait(timeout=5)
        self.p.stdin.close()
        self.p.stdout.close()


class WorkerProtocol(unittest.TestCase):
    def test_tech_stack_001_python_toolchain(self):
        import jarvis_cognition

        self.assertEqual(jarvis_cognition.ping(), "pong")

    def test_ready_ping_task_and_exit(self):
        w = Worker()
        self.assertEqual(w.first, "READY envleaks=0")
        w.send("PING")
        self.assertEqual(w.read(), "PONG")
        w.send("TASK t1 30")
        self.assertEqual(w.read(), "DONE t1 ok")
        w.close()
        self.assertEqual(w.p.returncode, 0)

    def test_progress_pause_and_resume(self):
        w = Worker()
        w.send("TASK p1 400 progress")
        lines = [w.read() for _ in range(2)]
        self.assertTrue(lines[0].startswith("PROGRESS p1 25 "), lines)
        self.assertTrue(lines[1].startswith("PROGRESS p1 50 "), lines)
        w.send("PAUSE p1")
        self.assertEqual(w.read(), "PAUSED p1")
        t = time.monotonic()
        # While paused nothing is reported and the task does not finish.
        self.assertEqual(select.select([w.p.stdout], [], [], 0.6)[0], [])
        w.send("RESUME p1")
        # The remaining output is fully determined: the ack, the last two reports, then the result.
        seen = [w.read() for _ in range(4)]
        self.assertIn("RESUMED p1", seen)
        self.assertTrue(any(x.startswith("PROGRESS p1 75 ") for x in seen), seen)
        self.assertIn("DONE p1 ok", seen)
        self.assertGreater(time.monotonic() - t, 0.5)
        w.close()

    def test_a_paused_task_can_still_be_cancelled(self):
        w = Worker()
        with tempfile.TemporaryDirectory() as d:
            marker = os.path.join(d, "cancelled")
            w.send(f"TASK c1 5000 marker:{marker}")
            w.send("PAUSE c1")
            self.assertEqual(w.read(), "PAUSED c1")
            w.send("CANCEL c1")
            deadline = time.monotonic() + 3
            while not os.path.exists(marker) and time.monotonic() < deadline:
                time.sleep(0.02)
            self.assertTrue(os.path.exists(marker))
        w.close()

    def test_environment_is_reported_not_trusted(self):
        w = Worker(env={"JARVIS_CANARY": "leak"})
        self.assertEqual(w.first, "READY envleaks=1", "the worker reports leaked JARVIS_* variables to the core")
        w.close()

    def test_duplicate_done_proposal_and_garbage_options(self):
        w = Worker()
        w.send("TASK a 10 dup")
        self.assertEqual([w.read(), w.read()], ["DONE a ok", "DONE a ok"])
        w.send("TASK b 400 propose:tool.echo:/x")
        self.assertEqual(w.read(), "PROPOSE b tool.echo /x")
        w.send("REPLY b DENIED")
        self.assertEqual(w.read(), "DONE b proposed:DENIED")
        w.send("TASK c 5 garbage")
        lines = [w.read() for _ in range(11)]
        self.assertEqual(sum(1 for line in lines if line.startswith("???garbage")), 10)
        w.close()

    def test_a_late_answer_to_a_proposal_is_reported_not_the_previous_one(self):
        # On a busy machine the core's answer can arrive after the task's own short wait: the result must
        # be this proposal's answer, never the one before it.
        w = Worker()
        w.send("TASK a 10 propose:tool.echo:/x")
        self.assertEqual(w.read(), "PROPOSE a tool.echo /x")
        w.send("REPLY a ALLOWED")
        self.assertEqual(w.read(), "DONE a proposed:ALLOWED")
        w.send("TASK b 10 propose:tool.shell:rm")
        self.assertEqual(w.read(), "PROPOSE b tool.shell rm")
        time.sleep(0.3)  # the task's own wait is over; the answer is not here yet
        w.send("REPLY b DENIED")
        self.assertEqual(w.read(), "DONE b proposed:DENIED")
        w.close()

    def test_concurrent_proposals_receive_only_their_correlated_replies(self):
        w = Worker()
        w.send("TASK a 0 propose:tool.echo:/x")
        self.assertEqual(w.read(), "PROPOSE a tool.echo /x")
        w.send("TASK b 0 propose:tool.shell:rm")
        self.assertEqual(w.read(), "PROPOSE b tool.shell rm")
        w.send("REPLY a ALLOWED")
        w.send("REPLY b DENIED")
        self.assertEqual(
            {w.read(), w.read()},
            {"DONE a proposed:ALLOWED", "DONE b proposed:DENIED"},
        )
        w.close()

    def test_cancel_interrupts_proposal_reply_wait_without_done(self):
        w = Worker()
        w.send("TASK c 0 propose:tool.echo:/x")
        self.assertEqual(w.read(), "PROPOSE c tool.echo /x")
        w.send("CANCEL c")
        self.assertEqual(select.select([w.p.stdout], [], [], 0.5)[0], [])
        w.send("PING")
        self.assertEqual(w.read(), "PONG")
        w.close()

    def test_cancel_stops_a_task_without_a_result(self):
        with tempfile.TemporaryDirectory() as d:
            marker = os.path.join(d, "cancelled")
            w = Worker()
            w.send(f"TASK x 5000 marker:{marker}")
            time.sleep(0.2)
            w.send("CANCEL x")
            deadline = time.time() + 3
            while not os.path.exists(marker) and time.time() < deadline:
                time.sleep(0.02)
            self.assertTrue(os.path.exists(marker), "the worker noticed the cancellation")
            w.send("PING")
            self.assertEqual(w.read(), "PONG", "and stays responsive; no DONE was sent for x")
            w.close()

    def test_escape_hooks_exist_only_with_the_self_test_flag(self):
        w = Worker()
        w.send("TASK e 5 escape:env:")
        self.assertEqual(w.read(), "DONE e ok", "without --self-test the hook is ignored")
        w.close()
        w = Worker("--self-test")
        w.send("TASK e 5 escape:env:")
        self.assertEqual(w.read(), "DONE e ENV:")
        w.close()


if __name__ == "__main__":
    unittest.main()
