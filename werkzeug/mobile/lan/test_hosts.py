#!/usr/bin/env python3
"""Exercise legacy/current invitation handoff without starting any real service."""
from pathlib import Path
import json
import os
import tempfile
import time
import unittest
from unittest.mock import Mock, patch

script = Path(__file__).with_name("hosts.sh").read_text()
embedded = script.split("3<<'PY'\n", 1)[1].split("signal.signal(signal.SIGHUP", 1)[0]
context = {}
with patch("sys.argv", ["hosts.sh", "panel", "Entwurf"]):
    exec(compile(embedded, "hosts.sh", "exec"), context)


class InvitationTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        context["STATE"] = Path(tmp.name)
        self.host = context["Backend"]("Entwurf")
        self.host.record = {"launched": int(time.time())}
        self.host.log.write_text("Pairing code: 123456 (expires in 300 seconds)\n")

    def test_legacy_code_never_restarts_service_from_web(self):
        self.host.stop = Mock(side_effect=AssertionError("unexpected stop"))
        self.assertEqual(json.loads(self.host.panel(False))["code"], "123456")
        self.assertTrue(json.loads(self.host.panel(True))["restartRequired"])
        self.host.record["launched"] -= 400
        self.assertEqual(json.loads(self.host.panel(False)), {"restartRequired": True})

    def test_existing_pipe_is_recognized_for_records_without_capability_bit(self):
        os.mkfifo(self.host.fifo)
        self.assertTrue(self.host.legacy_entwurf())
        self.host.log.write_text("Pairing code: 111111 (expires in 300 seconds) expires_at=1\n")

        def rotate():
            with self.host.log.open("a") as log:
                expiry = int(time.time()) + 250
                log.write(f"Pairing code: 123456 (expires in 300 seconds) expires_at={expiry}\n")

        self.host.refresh = Mock(side_effect=rotate)
        self.assertFalse(self.host.legacy_entwurf())
        self.assertEqual(json.loads(self.host.panel(False))["code"], "123456")
        self.host.refresh.assert_called_once()
        self.assertIn("expiresAt", json.loads(self.host.panel(False)))
        self.host.refresh.assert_called_once()

    def test_legacy_only_restarts_on_explicit_terminal_refresh(self):
        self.host.stop, self.host.start = Mock(), Mock()
        self.host.refresh()
        self.host.stop.assert_called_once()
        self.host.start.assert_called_once()

    def test_probe_passes_new_flag_only_if_supported(self):
        for supports in [True, False]:
            result = Mock(returncode=0, stdout=b"--pairing-stdin" if supports else b"--root")
            with patch("subprocess.run", return_value=result):
                _, args = context["launch_spec"]("Entwurf", {"ENTWURF_ROOT": str(context["STATE"])})
            self.assertEqual("--pairing-stdin" in args, supports)


if __name__ == "__main__":
    unittest.main()
