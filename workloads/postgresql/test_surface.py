import unittest
from pathlib import Path
import tempfile
import surface as s


class Cases(unittest.TestCase):
    def test_multi_statement(self):
        c = dict(id="e_01", feature="E", sql=["create table t(i int)", "select 'a;b'"])
        ops = s.steps(c)
        self.assertEqual(list(ops.values()), ["BEGIN", *c["sql"], "ROLLBACK"])
        self.assertEqual(len(ops), len(set(ops)))

    def test_transaction_case(self):
        ops = s.steps(dict(id="e_02", sql=["START TRANSACTION", "SET LOCAL x=1"]))
        self.assertEqual(
            list(ops.values()), ["START TRANSACTION", "SET LOCAL x=1", "ROLLBACK"]
        )

    def test_schedule_includes_optional(self):
        with tempfile.TemporaryDirectory() as t:
            p = Path(t)
            (p / "sql").mkdir()
            for name in ["a", "b", "other"]:
                (p / "sql" / f"{name}.sql").touch()
            (p / "parallel_schedule").write_text("# test: ignore\ntest: b a\n")
            self.assertEqual(s.schedule(p), ["b", "a", "other"])
            (p / "parallel_schedule").write_text("test: b b\n")
            with self.assertRaises(ValueError):
                s.schedule(p)

    def test_missing_and_shifted(self):
        for records in [[], [dict(cycle=0, op="other")], [dict(cycle=1, op="a")]]:
            with self.assertRaises(ValueError):
                list(s.checked(["a"], records))

    def test_unsupported_is_not_expected_error(self):
        self.assertEqual(s.classify("00000", "42601"), "rejected")
        self.assertEqual(s.classify("42601", "42703"), "different_error")
        self.assertEqual(s.classify("42601", "00000"), "unexpected_success")
        self.assertEqual(s.classify("42P01", "42P01"), "same_error")
        self.assertEqual(s.classify(None, None), "incomplete")

    def test_skipped_and_failed_clients_are_not_matches(self):
        with tempfile.TemporaryDirectory() as root:
            p = Path(root)
            (p / "t.out").write_text("SELECT 1;\n\\if :skip_test\n\\quit\n")
            row = dict(id="t", exit=0, bytes=10)
            self.assertEqual(
                "conditional_skip", s.compare_script(p, p, row, row)["status"]
            )
            self.assertEqual(
                "incomplete", s.compare_script(p, p, row, dict(row, exit=2))["status"]
            )

    def test_error_lines_and_different_output(self):
        with tempfile.TemporaryDirectory() as root:
            a, b = Path(root) / "a", Path(root) / "b"
            a.mkdir()
            b.mkdir()
            row = dict(id="t", exit=0, bytes=10)
            for p in (a, b):
                (p / "t.out").write_text(f"psql:{p}/t.sql:3: ERROR:  22003\n")
            self.assertEqual("match", s.compare_script(a, b, row, row)["status"])
            (b / "t.out").write_text("psql:t.sql:3: ERROR:  42601\n")
            self.assertEqual(
                [dict(line=3, reference=["22003"], target=["42601"])],
                s.compare_script(a, b, row, row)["changes"],
            )
            (a / "t.out").write_text("a\n")
            (b / "t.out").write_text("b\n")
            self.assertEqual(
                "different_output", s.compare_script(a, b, row, row)["status"]
            )

    def test_require_private_lab_address(self):
        for ip in ["127.0.0.1", "10.2.3.4", "172.20.0.1", "192.168.5.3"]:
            self.assertEqual(s.lab_host(ip), ip)
        for ip in ["0.0.0.0", "8.8.8.8", "169.254.169.254", "host", "127.0.0.1 other"]:
            with self.assertRaises(ValueError):
                s.lab_host(ip)
