"""Small checks for release gates and units, runnable without optional renderers."""
from copy import deepcopy
import unittest
from unittest.mock import patch

from report import high_water, joint_rounds, replay, shared_viewers
from results import (LABELS, budget, clear, group, limited_ssh, measure, native, pair, photo_matches, render, terminal)
import labels

SHA = "b"*64


class Results(unittest.TestCase):
    def test_label_trials_need_identical_graphics_and_visible_fallbacks(self):
        data = [[12, 10, 500, 4, None, None]]*2
        keys = {k:f"{i:064x}" for i,(k,_) in enumerate(labels.drawings())}
        keys["aliases"] = keys["entities"] = keys["sans"]
        rows = []
        for name, sha in keys.items():
            tools = {k:dict(first=dict(rgba_sha256=sha), samples=data, median=terminal.summary(data))
                     for k in ("before", "current", "capped")}
            rows.append(dict(id=name, rgba=sha, tools=tools, silent=dict(blocks=30, rows=4)))
        mem = [20000, 19000, 12000, 11000]
        cycle = dict(limit_mib=40, initial=mem,
                     rows=[dict(id=k, rgba=keys[k], opened=mem, closed=mem) for k in labels.CYCLE])
        record = dict(rows=rows, cycle=cycle, columns=terminal.COLUMNS, memory_columns_kib=budget.MEMORY,
                      warmups=1, runs=2, repeats=1, limit_mib=40, links={})
        labels.check(record)
        wrong, silent, over = (deepcopy(record) for _ in range(3))
        wrong["rows"][0]["tools"]["capped"]["first"]["rgba_sha256"] = SHA
        silent["rows"][1]["silent"]["blocks"] = 0
        over["cycle"]["rows"][0]["opened"] = [41000, *mem[1:]]
        for bad in wrong, silent, over:
            with self.assertRaises(ValueError):
                labels.check(bad)

    def test_clear_requires_the_median_and_paired_rounds(self):
        b = [100]*12
        self.assertTrue(clear([90]*10+[105,105], b))
        self.assertFalse(clear([91]*12, b))
        self.assertFalse(clear([69]*9+[101]*3, b))
        self.assertFalse(clear([89]*9+[100]*3, b))
        for runs in (6, 8, 12, 15):
            needed = (runs*5+5)//6
            for k in (needed-1,needed):
                self.assertEqual(clear([80]*k+[111]*(runs-k),[100]*runs), k==needed)
        with self.assertRaises(ValueError):
            clear([10], [70,90])

    def test_cli_cpu_is_in_microseconds_but_native_cpu_is_in_nanoseconds(self):
        raw = [[2_000_000,3000,8192],[4_000_000,7000,2048]]
        record = dict(samples=raw, median=render.summarize(raw), size=[1,1], file_bytes=1)
        result = measure("svg",record)
        self.assertEqual((result["ms"],result["cpu_ms"],result["peak_mib"]), (3,5,5))
        record["samples"] = [[wall,cpu*1000,rss,1100000,wall-1100000] for wall,cpu,rss in raw]
        record.update(median=native.summarize(record["samples"]),peak_bytes=1<<20,live_bytes=1<<19)
        result = measure("native",record)
        self.assertEqual([result[k] for k in ("ms","cpu_ms","peak_mib","heap_mib","parse_ms","raster_ms")],
                         [3,5,5,1,1.1,1.9])

    def test_trial_counts_keep_close_cases_and_omit_disqualified_pairs(self):
        def tool(ms, samples, eligible=True):
            return dict(ms=ms, trials={"ms":samples}, eligible=eligible)

        cases = [
            dict(tools={"a":tool(5,[5]*6), "b":tool(10,[10]*6)}),
            dict(tools={"a":tool(20,[20]*6), "b":tool(21,[19,20,21,21,22,23])}),
            dict(tools={"a":tool(1,[1]*6), "b":tool(10,[10]*6,False)}),
        ]
        result = pair(cases,"a","b","ms")
        self.assertEqual((result["wins"],result["close"],result["losses"]),(1,1,0))
        self.assertEqual((result["lower_trials"],result["trials"]),(10,12))
        self.assertAlmostEqual(result["ratio"],1.525)
        self.assertAlmostEqual(result["reduction"],(50+100/21)/2)

    def test_viewer_summary_uses_the_intersection_of_valid_thumbnails(self):
        def viewer(v, eligible=True):
            values = dict(ms=v,cpu_ms=v,peak_mib=v)
            return dict(values, trials={k:[v]*8 for k in values}, eligible=eligible)
        rows = [
            dict(tools={"current-zlib":viewer(10), "chafa":viewer(20), "timg":viewer(30)}),
            dict(tools={"current-zlib":viewer(50), "chafa":viewer(10), "timg":viewer(10,False)}),
        ]
        lines = shared_viewers({"groups":{("ssh",4):rows}})
        self.assertIn("| 4 | 1 | Chafa | 1 / 0 / 0 |",lines[-3])
        self.assertIn("| 4 | 1 | timg | 1 / 0 / 0 |",lines[-2])
        self.assertIn("2.00× | 50.0%",lines[-3])
        self.assertIn("3.00× | 66.7%",lines[-2])

    def test_joint_rounds_require_strictly_less_than_both_in_the_same_round(self):
        times = {"current-zlib":[3,3,3,3], "chafa":[4,2,4,3], "timg":[2,4,4,5]}
        row = dict(tools={k:dict(trials={"ms":v}) for k,v in times.items()})
        self.assertEqual(joint_rounds([row],"ms"),(1,4))
        times["chafa"].pop()
        with self.assertRaises(ValueError):
            joint_rounds([row],"ms")

    def test_replay_rejects_changed_bytes_or_pixels_and_restores_affinity(self):
        from pathlib import Path
        result = dict(size=[1,1],sha256=SHA,rgba_sha256=SHA)
        row = dict(id="line",sha256=SHA,tools=dict(current=result))
        original = {1,2,3,4,5}
        with (patch("report.os.sched_getaffinity",return_value=original),
              patch("report.os.sched_setaffinity") as affinity,
              patch("report.generate",return_value={"line":Path("line.svg")}),
              patch("report.digest",return_value=SHA),
              patch("report.render.execute") as run):
            for field in ("sha256","rgba_sha256"):
                run.return_value = None,dict(result,**{field:"a"*64})
                with self.assertRaisesRegex(ValueError,field):
                    replay(Path("format_io"),dict(rows=[row],cpus=[1,2,3,4]))
                affinity.assert_called_with(0,original)

    def test_partial_or_different_renders_cannot_win(self):
        data = [[500,90,100],[700,95,150]]
        record = dict(samples=data,median=render.summarize(data),file_bytes=7,size=[8,9],
                      sha256=SHA,rgba_sha256=SHA)
        measurement = dict(white=0.,black=0.,white_mae=0.,black_mae=0.)
        quality = dict(resvg=measurement,librsvg=measurement)
        row = dict(id="line",label=LABELS["line"],sha256=SHA,
                   tools={k:record for k in render.RENDERERS},between=measurement,
                   comparisons=dict(before=quality,current=quality))
        def check(r):
            render.check(dict(runs=2,columns=render.COLUMNS,rows=[r]))
        check(row)
        for change in (dict(comparisons=dict(before=quality)),dict(between={}),
                       dict(tools={**row["tools"], "current":{**record, "size":[9,8]}})):
            with self.assertRaises(ValueError):
                check({**row,**change})
        partial = deepcopy(row)
        partial["comparisons"]["before"] = dict(resvg=measurement, librsvg={**measurement,"black":1.01})
        check(partial)
        trials = [group("svg",r) for r in (row,partial)]
        self.assertEqual(pair(trials,"current","before","ms")["total"],1)
        self.assertEqual(pair(trials,"current","librsvg","ms")["total"],2)

    def test_repeated_photo_checks_use_full_inputs_and_both_decoders(self):
        case = dict(file="a.jpg", sha256=SHA, scale=1,
                    results={k:dict(sha256=SHA) for k in ("image","cmedit")})
        former = [case,dict(case,scale=2)]
        self.assertEqual(photo_matches(former,[case]),(1,1))
        self.assertEqual(photo_matches(former[1:],[case]),(0,0))
        self.assertEqual(photo_matches(former,[dict(case,sha256="a"*64)]),(0,0))
        for k in case["results"]:
            changed = deepcopy(case)
            changed["results"][k]["sha256"] = "a"*64
            self.assertEqual(photo_matches(former,[changed]),(1,0))

    def test_compare_premultiplied_pixels_on_two_mattes(self):
        a = bytes([255,0,0,128,54,43,21,0])
        b = bytes([128,0,0,128,0,0,0,0])
        self.assertTrue(render.passes(native.compare((2,1),a,b)))
        with self.assertRaises(ValueError):
            native.compare((2,1),a,a)
        wrong = native.compare((2,1),bytes([255]*8),bytes(8))
        self.assertEqual((wrong["white"],wrong["black"]), (0,100))

    def test_terminal_requires_correct_flags_a_preview_before_the_frame_and_checked_pixels(self):
        binaries = dict.fromkeys(("before","current","chafa","timg"))
        commands = terminal.commands(binaries,"paced",1)
        flags = {k:dict(args=f,reply=m) for k,_,f,m,_ in commands}
        sample = [100,5,4096,4,None,None]
        samples = [sample,sample]
        shape = dict(encoding="raw",width=10,height=12,wire_bytes=600,rgba_sha256=SHA)
        tool = dict(samples=samples,median=terminal.summary(samples),first=shape)
        row = dict(mode="paced",id="chart",sha256=SHA,checked_view=SHA,before_view=SHA,before_notes="-",
                   tools={k:tool for k in flags})
        report = dict(rows=[row],columns=terminal.COLUMNS,runs=2,cpus=[1],mbps=10,inputs={"chart":SHA},
                      flags=dict(paced=flags))
        terminal.check(report)
        proof = dict(white=0.,black=0.,white_mae=0.,black_mae=0.)
        row["thumbnail"] = {"timg":proof,"before-zlib":proof,"chafa":{**proof,"black":1.01}}
        scores = group("ssh",row)["tools"]
        self.assertTrue(scores["timg"]["eligible"])
        self.assertFalse(scores["chafa"]["eligible"])
        self.assertEqual(scores["chafa"]["ms"],100.)
        changed = deepcopy(report)
        changed["flags"]["paced"]["timg"]["args"].pop()
        with self.assertRaises(ValueError):
            terminal.check(changed)
        with self.assertRaises(ValueError):
            terminal.check({**report,"rows":[{**row,"checked_view":"a"*64}]})
        for first,through in [(101,20),(10,5000),(5,None)]:
            late = [sample[:4]+[first,through]]*2
            new = {**tool,"samples":late,"median":terminal.summary(late)}
            altered = {**row,"tools":{**row["tools"],"current-zlib":new}}
            with self.assertRaises(ValueError):
                terminal.check({**report,"rows":[altered]})

    def test_memory_cap_requires_every_input_and_every_cycle(self):
        mem = [28*1024,23*1024,19*1024,10*1024]
        cycles = [dict(limit_mib=limit,initial=mem,
                       rows=[dict(id=k,rgba=SHA,opened=mem,closed=mem) for k in budget.CYCLE]) for limit in (0,48)]
        frame = dict(rgba_sha256=SHA,peak_kib=26000,width=48,height=48,wire_bytes=1024)
        data = dict(runs=1, repeats=1,memory_columns_kib=budget.MEMORY,limit_mib=40,cycle_limit_mib=48,
                    inputs=dict.fromkeys(LABELS,SHA),rgba=dict.fromkeys(LABELS,SHA),
                    fresh={k:[frame] for k in LABELS},cycles=cycles)
        budget.check(data)
        missing = deepcopy(data)
        del missing["fresh"]["grid"]
        wrong = deepcopy(data)
        wrong["cycles"][0]["rows"][0]["rgba"] = "a"*64
        over = deepcopy(data)
        over["cycles"][1]["rows"][0]["opened"] = [64*1024,*mem[1:]]
        for changed in (missing,wrong,over):
            with self.assertRaises(ValueError):
                budget.check(changed)

    def test_cell_timings_do_not_promote_a_warning_to_a_speed_win(self):
        trials = [[12.0, 9.0, 1400, 10.0, None, None]]*2
        tool = dict(samples=trials, median=terminal.summary(trials), first=dict(blocks=14,rows=8))
        row = dict(id="applet",sha256=SHA,tools=dict(before=tool,current=tool))
        self.assertTrue(group("cells",row,viewport_notes="-")["tools"]["before"]["eligible"])
        checked = group("cells",row,viewport_notes="Unsupported SVG filter")["tools"]
        self.assertFalse(checked["before"]["eligible"])
        self.assertTrue(checked["current"]["eligible"])
        self.assertEqual(checked["before"]["ms"],12.0)

    def test_largest_resident_reading_can_precede_the_last_snapshot(self):
        initial = [12000,12000,7300,7300]
        session = dict(initial=initial,rows=[dict(opened=[27000,26000,20500,20500],
                                                  closed=[27000,20500,19900,10500])])
        self.assertEqual(high_water(session),20500)

    def test_capped_ssh_needs_the_same_pixels_and_limit_on_every_trial(self):
        memory = dict(cpus=[2],limit_mib=40,editor=SHA,inputs=dict.fromkeys(LABELS,SHA),
                      rgba=dict.fromkeys(LABELS,SHA),fresh={k:[dict(width=8,height=9)] for k in LABELS})
        raw = [[110,19,900,12,42,100]]*3
        first = dict(rgba_sha256=SHA,width=8,height=9,encoding="zlib",wire_bytes=800)
        entry = dict(first=first,samples=raw,median=terminal.summary(raw))
        modes = limited_ssh.MODES
        rows = [dict(id=k,tools=dict.fromkeys(modes,entry)) for k in LABELS]
        options = dict(binaries=dict.fromkeys(("ssh","sshd","bwrap"),SHA),mbps=10,ssh_rtt_ms=40)
        links = {(k,1):dict(options,negotiated=k) for k in modes}
        record = dict(memory,**options,negotiated={k:k for k in modes},columns=terminal.COLUMNS,
                      rows=rows,warmups=1,runs=3)
        limited_ssh.check(record,memory,links)
        for key, value in (("width",9),("rgba_sha256","a"*64)):
            bad = deepcopy(record)
            bad["rows"][0]["tools"]["ssh"]["first"][key] = value
            with self.assertRaises(ValueError):
                limited_ssh.check(bad,memory,links)
        excess = [[110,41,900,12,42,100],*raw[1:]]
        entry.update(samples=excess,median=terminal.summary(excess))
        with self.assertRaises(ValueError):
            limited_ssh.check(record,memory,links)


if __name__ == "__main__":
    unittest.main()
