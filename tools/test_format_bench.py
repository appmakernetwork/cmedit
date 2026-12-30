"""Check the release comparison's accounting without external programs."""
import copy
import csv
import io
import unittest
from unittest.mock import patch

from format_bench import Case, cases, check, commands, summarize, trials
from format_report import direction, measurements, session_stats, spreadsheet, summary, tables


def result(times, sha="a", pixels=None):
    samples = [[ms*1_000_000, 1500, 2048] for ms in times]
    validation = {"rgba_sha256": pixels*64} if pixels else {}
    return dict(samples=samples, median=summarize(samples), sha256=sha*64, validation=validation)


class FormatBench(unittest.TestCase):
    def test_units_and_inclusive_quartiles(self):
        row = result([3, 1, 4, 2])
        self.assertEqual(row["median"], dict(wall_ms=2.5, cpu_ms=1.5, peak_mib=2,
                                             q1_ms=1.75, q3_ms=3.25))

    @patch("format_bench.shutil.which", return_value="/bin/tool")
    def test_png_peers_differ_only_in_compression(self, _which):
        for case in cases():
            if case.op == "png":
                jobs = commands(case, {}, True)
                fast = jobs["magick"]
                flag = fast.index("-define")
                self.assertEqual(fast[flag+1], "png:compression-level=1")
                self.assertEqual(fast[:flag] + fast[flag+2:], jobs["magick-default"])

    def test_rotating_order_and_untimed_output_validation(self):
        seen = []

        def invoke(case, name, cmd, folder, helper, expected):
            seen.append((name, helper))
            if expected is None:
                return dict(samples=[], sha256="a"*64, validation={})
            return [2, 1, 3]

        commands = {"before": [], "current": [], "peer": []}
        case = Case("test", "test", "test", "sample", "convert", ())
        with patch("format_bench.invoke", invoke):
            trials(case, commands, None, "clock", 3, 1)
        self.assertEqual(seen[:3], [(n, None) for n in commands])
        self.assertEqual([name for name, helper in seen if helper == "clock"],
                         ["current", "peer", "before", "peer", "before", "current",
                          "before", "current", "peer"])

    def test_lower_or_higher_requires_size_and_consistency(self):
        ref = result([100]*12)
        self.assertEqual(direction(result([90]*10+[111]*2), ref, 0), -1)
        self.assertEqual(direction(result([110]*10+[88]*2), ref, 0), 1)
        self.assertEqual(direction(result([91]*12), ref, 0), 0)
        self.assertEqual(direction(result([50]*9+[150]*3), ref, 0), 0)
        stats = summary({"workloads": [{"tools": dict(before=ref, current=result([60]*12),
                                                       magick=result([120]*12), other=result([40]*12))}]})
        self.assertEqual(stats["Fastest peer"], [0, 0, 1, 0, 1, 0])
        self.assertEqual(stats["ImageMagick"], [1, 0, 0, 0, 1, 0])

    def test_encoded_bytes_can_change_but_decoded_pixels_must_match(self):
        row = dict(id="export", op="png", file="image.bmp",
                   tools=dict(before=result([30, 35], "a", "c"), current=result([10, 15], "b", "c")),
                   reopen=dict(before=result([20, 20], "c"), current=result([20, 25], "c")))
        report = dict(schema=1, runs=2, workloads=[row])
        check(report)
        for group in ("tools", "reopen"):
            changed = copy.deepcopy(report)
            entry = changed["workloads"][0][group]["current"]
            entry["validation"]["rgba_sha256"] = "d"*64
            with self.assertRaisesRegex(ValueError, "changed output"):
                check(changed)
        row["tools"]["current"]["samples"][0][0] *= 2
        with self.assertRaisesRegex(ValueError, "invalid summary"):
            check(report)

    def test_curve_antialiasing_requires_the_two_exact_hashes_and_reference_bounds(self):
        tools = dict(before=result([30, 35], "a", "c"), current=result([10, 15], "b", "d"))
        for tool in tools.values():
            tool["validation"].update(width=1440, height=1120, mean_error=1.23)
        report = dict(schema=1, runs=2, workloads=[dict(id="curves", op="svg", tools=tools)])
        with self.assertRaises(ValueError):
            check(report)
        proof = dict(width=1440, height=1120, before="c"*64, current="d"*64, alpha_max=0,
                     white=dict(maximum=2, total=148751), black=dict(maximum=2, total=148751))
        tools["current"]["validation"]["antialias"] = proof
        check(report)
        for change in (dict(before="b"*64), dict(alpha_max=1), dict(black=dict(maximum=3, total=3))):
            tools["current"]["validation"]["antialias"] = {**proof, **change}
            with self.assertRaises(ValueError):
                check(report)
        tools["current"]["validation"]["antialias"] = proof
        tools["current"]["validation"]["mean_error"] = 6
        with self.assertRaises(ValueError):
            check(report)

    def test_writer_and_reopen_changes_are_independent(self):
        row = dict(id="png", op="png", category="Export", label="PNG · painting", file="src.bmp", bytes=4096,
                   tools=dict(before=result([40]*6, "a", "c"), current=result([10]*6, "b", "c")),
                   reopen=dict(before=result([20]*6, "c"), current=result([25]*6, "c")))
        for group in ("tools", "reopen"):
            for entry in row[group].values():
                entry["bytes"] = 2048
        rows = measurements(dict(schema=1, runs=6, workloads=[row]))
        self.assertEqual([r["change"] for r in rows], [[-1, 0, 0], [1, 0, 0]])
        self.assertIn("4.0 KiB input", rows[0]["note"])
        self.assertIn("2.0 KiB from the baseline writer", rows[1]["note"])
        text = tables(dict(sets=[rows], runs=[6], counts=[], memory=[], jpeg={},
                           artwork=dict(runs=6, rows=rows)))
        self.assertIn("**4.00×**", text)
        self.assertIn("**0.80×**", text)
        self.assertIn("PNG · artwork | 2.0 | 2.0 |  | 20.00 / 25.00", text)

    def test_spreadsheet_keeps_units_and_unmeasured_fields_separate(self):
        export = dict(id="png", label="PNG, 1 MP", group="Export",
                      tools=dict(current=[10, 25, 31, 1.5, 8, 13]))
        doc = dict(id="input.csv", label="input.csv", group="Open heap", tools=dict(current=[3, 7]))
        text = spreadsheet(dict(sets=[[export]], runs=[12], memory=[doc], heapRuns=3))
        picture, heap = csv.DictReader(io.StringIO(text))
        self.assertNotIn(None, picture)
        self.assertNotIn(None, heap)
        self.assertEqual((picture["label"], picture["wall_q3_ms"]), ("PNG, 1 MP", "13"))
        self.assertEqual((picture["encoded_bytes"], picture["open_heap_bytes"]), ("1536", ""))
        self.assertEqual((heap["open_heap_bytes"], heap["requested_heap_bytes"]), ("3072", "7168"))
        self.assertEqual((heap["peak_rss_mib"], heap["wall_ms"]), ("", ""))

    def test_terminal_trials_verify_session_count_and_medians(self):
        samples = [{"type_p50_ms": value} for value in [0.05, 0.06, 0.09, 1.2]]
        case = dict(samples={"Rust": samples}, medians={"Rust": {"type_p50_ms": 0.075}})
        self.assertEqual(session_stats(case, "Rust", 4, "text")[1], samples)
        with self.assertRaisesRegex(ValueError, "incomplete"):
            session_stats(case, "Rust", 5, "text")
        samples[2]["type_p50_ms"] = 0.12
        with self.assertRaisesRegex(ValueError, "incorrect"):
            session_stats(case, "Rust", 4, "text")

    def test_after_close_is_checked_for_each_open(self):
        entry = dict(shape=[1], before=[[8, 6, 0]], current=[[7, 6, 0]])
        report = dict(schema=1, cpus=[2], runs=2,
                      workloads=[dict(id="sample", file="sample.txt", op="convert",
                                      tools=dict(before=result([5, 6]), current=result([3, 4])))],
                      retention=dict(files={"sample.txt": entry}, runs=1, shape=["bytes"]))
        check(report)
        entry["current"][0][-1] = 1
        with self.assertRaisesRegex(ValueError, "after opening and closing"):
            check(report)


if __name__ == "__main__":
    unittest.main()
