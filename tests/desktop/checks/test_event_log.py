import json
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from event_log import records, reports_write


class ReportTests(unittest.TestCase):
    def test_partial_last_record(self):
        with TemporaryDirectory() as folder:
            path = Path(folder) / "report.jsonl"
            self.assertEqual(records(path), [])
            path.write_bytes(b'{"first":1}\n{"currency":"\xe2')
            self.assertEqual(records(path), [{"first": 1}])
            with path.open("ab") as stream:
                stream.write(b'\x82\xac"}\n')
            self.assertEqual(records(path)[1], {"currency": "€"})
            path.write_bytes(b'invalid\n')
            with self.assertRaises(json.JSONDecodeError):
                records(path)

    def test_a_glow_is_not_an_agent_notice(self):
        event = {"glowing": ["a", "b"], "by_agent": ["b"]}
        self.assertTrue(reports_write(event, "a", False))
        self.assertFalse(reports_write(event, "a", True))
        self.assertTrue(reports_write(event, "b", True))
        self.assertFalse(reports_write(event, "c", False))
