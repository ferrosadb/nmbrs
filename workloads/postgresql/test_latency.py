import unittest
import latency


class Latency(unittest.TestCase):
    def test_strict_cutoff(self):
        self.assertEqual(
            latency.score([100] * 3, [120] * 3, "match")["verdict"], "within"
        )
        self.assertEqual(
            latency.score([100] * 3, [121] * 3, "match")["verdict"], "slow"
        )

    def test_ineligible(self):
        for status in [
            "different_result",
            "incomplete",
            "same_error",
            "conditional_skip",
        ]:
            self.assertEqual(
                latency.score([100] * 3, [999] * 3, status)["verdict"], "unscored"
            )
        self.assertEqual(
            latency.score([0] * 3, [12] * 3, "match")["verdict"], "unscored"
        )
        with self.assertRaises(ValueError):
            latency.score([1], [1], "match")

    def test_medians_not_best(self):
        self.assertEqual(
            latency.score([100, 100, 50], [10, 121, 500], "match")["verdict"], "slow"
        )

    def test_timing_is_not_output(self):
        self.assertEqual(latency.time_ns(b"Time: 1.241 ms\n"), 1241000)
        self.assertEqual(
            latency.time_ns(b"Time: 1200.594 ms (00:01.201)\n"), 1200594000
        )
        self.assertIsNone(latency.time_ns(b" Time: 12.345 ms\n"))

    def test_select_is_anchored_by_sql_and_answer_not_ordinal(self):
        import io

        data = b"SELECT bad;\npsql:1: ERROR:  42P01\nTime: 0.050 ms\nSELECT 42;\n val\n----\n 42\n(1 row)\n\nTime: 0.121 ms\n"
        answer = latency.selects(io.BytesIO(data))
        self.assertEqual(len(answer), 1)
        self.assertEqual(list(answer.values()), [121000])
        self.assertEqual(
            answer, latency.selects(io.BytesIO(data.split(b"0.050 ms\n")[1]))
        )
        self.assertFalse(latency.selects(io.BytesIO(data + data)))
        self.assertNotEqual(
            answer.keys(),
            latency.selects(io.BytesIO(data.replace(b" 42\n", b" 44\n"))).keys(),
        )
