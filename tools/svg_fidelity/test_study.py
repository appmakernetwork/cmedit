"""Offline regressions for the follow-up report and large-font controls."""
from copy import deepcopy
import csv
import hashlib
import io
from pathlib import Path
import unittest
from unittest.mock import patch

import collection
import study


class Study(unittest.TestCase):
    def test_collection_covers_all_four_faces_with_a_short_final_page(self):
        pages = list(collection.pages())
        self.assertEqual(len(pages), 164)
        self.assertEqual(pages[0], ("sans-4e00", dict(study.labels.drawings())["grid"].encode()))
        for face in collection.FACES:
            text = b"".join(s for k,s in pages if k.rsplit("-", 1)[0] == face).decode()
            ideographs = [ord(c) for c in text if not c.isascii()]
            self.assertEqual(ideographs, list(range(0x4e00, 0x9ff0)))

    def test_collection_cannot_reuse_a_frame_or_omit_a_close(self):
        inputs = [("a", b"first"), ("b", b"second")]
        readings = [36000, 34000, 18000, 11000]
        controls = {k:dict(input=hashlib.sha256(s).hexdigest(), rgba=k*64) for k,s in inputs}
        cycle = dict(limit_mib=40, initial=readings,
                     rows=[dict(id=k, rgba=k*64, opened=readings, closed=readings) for k,s in inputs])
        data = dict(controls=controls, cycle=cycle, memory_columns_kib=study.budget.MEMORY,
                    fonts={face[2]:"0"*64 for face in collection.FACES.values()})
        with patch("collection.pages", return_value=inputs):
            self.assertEqual(collection.check(data), 2)
            repeat, missing, wrong, over = (deepcopy(data) for _ in range(4))
            repeat["controls"]["b"]["rgba"] = repeat["cycle"]["rows"][1]["rgba"] = "a"*64
            missing["cycle"]["rows"].pop()
            wrong["cycle"]["rows"][0]["rgba"] = "e"*64
            over["cycle"]["rows"][0]["opened"] = [41000, *readings[1:]]
            for bad in (repeat, missing, wrong, over):
                with self.assertRaises(ValueError):
                    collection.check(bad)

    def test_counts_require_both_backgrounds_even_on_an_empty_reference(self):
        sample = dict(group="pairs", name="demo")
        for engine in ("resvg", "librsvg", "firefox"):
            sample[engine+"_ink"] = int(engine != "librsvg")
            for prefix in ("before", "current"):
                sample[f"{prefix}_{engine}_0"] = "0.97"
                sample[f"{prefix}_{engine}_255"] = "1.00"
        sample["before_firefox_0"] = "1.01"
        sample["current_librsvg_255"] = "3.20"
        with patch("study.rows", return_value=[sample]):
            ratings = list(csv.DictReader(io.StringIO(study.fidelity(Path(".")))))
        self.assertEqual([r["nonempty_reference"] for r in ratings], ["1", "1", "0"])
        self.assertEqual([r["before_pass"] for r in ratings], ["0", "1", "1"])
        self.assertEqual([r["current_pass"] for r in ratings], ["1", "1", "0"])

    def test_remote_label_claim_needs_both_releases_and_the_full_local_frame(self):
        sample = [115, 17, 600, 5, None, None]
        shape = dict(wire_bytes=450, rgba_sha256="a"*64)
        trial = dict(first=shape, samples=[sample]*8, median=study.terminal.summary([sample]*8))
        settings = dict(editors=["old","new"], fonts={}, source="tree", cpus=[2], mbps=10, ssh={},
                        links={"ssh":{}, "ssh-c":{}}, rtt_ms=40, columns=study.terminal.COLUMNS)
        row = dict(id="mixed", input="x")
        tools = {k:deepcopy(trial) for k in ("before", "current")}
        control = dict(settings, rows=[dict(row, rgba="a"*64, tools=tools)])
        remote = {mode:deepcopy(tools) for mode in settings["links"]}
        result = dict(settings, rows=[dict(row, results=remote)], runs=8, warmups=1)
        study.label_links.check(result,control)
        pixel, missing, speed = (deepcopy(result) for _ in range(3))
        pixel["rows"][0]["results"]["ssh-c"]["before"]["first"]["rgba_sha256"] = "c"*64
        del missing["rows"][0]["results"]["ssh"]["before"]
        speed["mbps"] = 20
        for changed in pixel, missing, speed:
            with self.assertRaises(ValueError):
                study.label_links.check(changed,control)

    def test_replay_checks_png_and_pixels_and_restores_affinity_on_error(self):
        frame = dict(sha256="image", rgba_sha256="pixels", size=[4,4])
        row = dict(id="shape", sha256="input", tools={"current":frame})
        runs = {"render-4":dict(cpus=[2,3,4,5],rows=[row]),
                "effects-4":dict(rows=[]), "lettering":dict(rows=[])}
        initial = {1,2,3,4,5}
        with (patch("study.os.sched_getaffinity",return_value=initial),
              patch("study.os.sched_setaffinity") as pin,
              patch("study.generate",return_value={"shape":Path("shape.svg")}),
              patch("study.lettering.inputs",return_value=[]),
              patch("study.digest",return_value="input"),
              patch("study.render.execute") as render):
            for field in ("sha256","rgba_sha256","size"):
                render.return_value = None,{**frame, field:None}
                with self.assertRaisesRegex(ValueError, "PNG changed"):
                    study.replay(runs,Path("."))
                self.assertEqual(pin.call_args.args,(0,initial))

    def test_memory_uses_the_highest_observation_even_before_the_last_reading(self):
        low = [22000,21000,11000,10000]
        high = [33000,32000,19000,17000]
        session = dict(limit_mib=40, initial=low, rows=[dict(opened=high, closed=low)])
        data = {k:dict(cycle=session,cycles=[session]) for k in ("collection","labels","pressure-1","pressure-4")}
        for row in csv.DictReader(io.StringIO(study.memory(data))):
            self.assertEqual((row["peak_rss_kib"], row["peak_virtual_kib"], row["last_close_rss_kib"]),
                             ("19000", "33000", "10000"))


if __name__ == "__main__":
    unittest.main()
