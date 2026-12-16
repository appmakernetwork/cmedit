"""Negative checks for the published assertion counts and trace comparison."""

from contextlib import redirect_stdout
from hashlib import sha256
from io import StringIO
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase, main
from unittest.mock import patch

import original_summary as summary
import original_trace as trace


class TraceTests(TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory()))
        self.enterContext(patch.object(trace, "PARITY", self.root))

    def test_source_hashes_are_byte_exact(self):
        source = self.root / "Spec.hs"
        source.write_bytes(b"main = pure ()\n")
        digest = sha256(source.read_bytes()).hexdigest()
        (self.root / "inventory.tsv").write_text(
            f"source\tlines\tsha256\timports\nSpec.hs\t1\t{digest}\t\n"
        )
        trace.verify_sources(self.root)
        source.write_bytes(b"main = pure ()\r\n")
        with self.assertRaisesRegex(ValueError, "Spec.hs"):
            trace.verify_sources(self.root)

    def test_only_a_complete_passing_run_can_provide_locations(self):
        self.enterContext(redirect_stdout(StringIO()))
        (self.root / "checks.tsv").write_text(
            "source\tline\tlabel\nSpec.hs\t12\tone\nSpec.hs\t15\ttwo\n"
        )
        sites = {("Spec.hs", 12), ("Spec.hs", 15)}
        output = (
            "CMEDIT-CHECK\t1\tSpec.hs\t12\tone (got 7)\n"
            "CMEDIT-CHECK\t2\tSpec.hs\t15\ttwo\n"
            "Passed 2, failed 0\n"
        )
        self.assertEqual(
            trace.numbered(output, sites).splitlines()[1:],
            ["1\tSpec.hs\t12\tone", "2\tSpec.hs\t15\ttwo"],
        )
        for changed in [
            output.replace("failed 0", "failed 1"),
            output.replace("Passed 2", "Passed 3"),
            output.replace("2\tSpec", "1\tSpec"),
            output.replace("15\t", "99\t"),
            output.replace("15\t", "12\t"),
        ]:
            with self.subTest(text=changed), self.assertRaises(ValueError):
                trace.numbered(changed, sites)


class ReportTests(TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(TemporaryDirectory()))
        self.enterContext(patch.multiple(summary, PARITY=self.root, TESTS=self.root))
        (self.root / "a.rs").write_text("t.ok(1, cond);\nt.ok(2, flag);\n")
        (self.root / "assertions.tsv").write_text(
            "id\tsource\trust\tassertion\n1\tSpec.hs\ta\trepeated\n2\tSpec.hs\ta\trepeated\n"
        )
        (self.root / "known.tsv").write_text("id\treason\tobserved\n2\tgap\tmismatch\n")
        self.report = self.root / "results.tsv"
        self.report.write_text(
            "id\tsource\trust\tstatus\tassertion\tdifference\treason\n"
            "1\tSpec.hs\ta.rs:1\tpass\trepeated\t\t\n"
            "2\tSpec.hs\ta.rs:2\tknown failure\trepeated\tmismatch\tgap\n"
        )
        self.trace = self.root / "trace.tsv"
        self.trace.write_text(
            "run_id\tsource\tassertion\n1\tSpec.hs\trepeated\n2\tSpec.hs\trepeated\n"
        )

    def test_repeated_checks_have_independent_results(self):
        counts = summary.summarize(self.report, trace=self.trace)
        self.assertEqual(counts["Spec.hs"], {"pass": 1, "known failure": 1})

    def test_clean_run_still_requires_every_assertion(self):
        (self.root / "reference.txt").write_text("abc1234\n")
        (self.root / "known.tsv").write_text("id\treason\tobserved\n")
        header, one, two = self.report.read_text().splitlines()
        two = two.replace("known failure", "pass").replace("mismatch\tgap", "\t")
        self.report.write_text("\n".join([header, one, two]) + "\n")
        counts = summary.summarize(self.report, trace=self.trace)
        self.assertEqual(counts["Spec.hs"], {"pass": 2})
        self.assertIn("2 passed (100.0%)", summary.markdown(counts))
        self.report.write_text("\n".join([header, one]) + "\n")
        with self.assertRaises(ValueError):
            summary.summarize(self.report)

    def test_invalid_results_cannot_be_published(self):
        header, one, two = self.report.read_text().splitlines()
        for case in (
            [one],
            [two, one],
            [one, two, two],
            [one, two.replace("2\tSpec", "3\tSpec")],
            [one.replace("pass", "pending"), two],
            [one.replace("pass", "unavailable"), two],
            [one, two.replace("known failure", "pass")],
            [one, two.replace("mismatch", "other failure")],
            [one, two.replace("gap", "different")],
            [one.replace("a.rs:1", "a.rs:0"), two],
            [one.replace("a.rs:1", "a.rs:3"), two],
            [one.replace("a.rs", "b.rs"), two],
            [one, two.replace("repeated", "different")],
        ):
            with self.subTest(rows=case):
                self.report.write_text("\n".join([header, *case]) + "\n")
                with self.assertRaises(ValueError):
                    summary.summarize(self.report)

    def test_trace_preserves_generated_cases_at_one_location(self):
        text = "run_id\tsource\tline\tassertion\n1\tSpec.hs\t5070\trepeated\n2\tSpec.hs\t5070\trepeated\n"
        self.trace.write_text(text)
        self.assertEqual(len(summary.trace_rows(self.trace)), 2)
        summary.summarize(self.report, fresh_trace=self.trace)
        self.trace.write_text(text.replace("5070", "0"))
        with self.assertRaises(ValueError):
            summary.summarize(self.report, fresh_trace=self.trace)

    def test_trace_source_and_name_are_checked_independently(self):
        trace = self.trace.read_text()
        for changed in (
            trace.replace("Spec.hs", "X.hs"),
            trace.replace("repeated", "other"),
        ):
            self.trace.write_text(changed)
            with self.assertRaises(ValueError):
                summary.summarize(self.report, fresh_trace=self.trace)

    def test_escaped_html_with_source_locations(self):
        # Unknown labels and observed diagnostics are never executable.
        hostile = '</script><script>throw "injected"</script>'
        (self.root / "reference.txt").write_text("abc1234\n")
        self.trace.write_text(
            "run_id\tsource\tline\tassertion\n1\tSpec.hs\t21\trepeated\n2\tSpec.hs\t21\trepeated\n"
        )
        self.report.write_text(self.report.read_text().replace("mismatch", hostile))
        out = self.root / "index.html"
        summary.write_html(self.report, self.trace, out)
        text = out.read_text()
        self.assertNotIn(hostile, text)
        payload = json.loads(text.split('id="data">')[1].split("</script>")[0])
        self.assertEqual(
            payload["rows"][1],
            [2, "Spec.hs", "21", "a.rs:2", "repeated", hostile, "gap"],
        )

    def test_allow_renumbered_measurements_only_in_a_fresh_trace(self):
        label = "check under 50 ms (took 12 ms)"
        checks = {4858: ["Spec.hs", "a", label]}
        changed = label.replace("12 ms", "9 ms")
        self.trace.write_text(f"run_id\tsource\tassertion\n4858\tSpec.hs\t{changed}\n")
        summary.check_trace(checks, self.trace, fresh=True)
        with self.assertRaises(ValueError):
            summary.check_trace(checks, self.trace, fresh=False)
        self.assertFalse(summary.same_label(4858, label, label.replace("50", "10")))
        self.assertFalse(summary.same_label(4857, label, changed))
        self.assertFalse(
            summary.same_label(2476, "JS ratio 2x for 4x", "JS ratio 5x for 8x")
        )
        self.assertFalse(summary.same_label(7385, "a 1 MiB OSC 52", "a 2 MiB OSC 52"))


if __name__ == "__main__":
    main()
