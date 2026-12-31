"""Small regression checks for the independent benchmarks, without external binaries."""
import base64
import io
from pathlib import Path
import tempfile
import unittest
import zlib
from unittest.mock import Mock, patch

from PIL import Image

from codec_bench import run
import image_open
import raster_compare
import svg_icons
from svg_external import different, flatten


def message(head, body=b""):
    encoded = b";" + base64.b64encode(body) if body else b""
    return b"\x1b_G" + head + encoded + image_open.END


class Comparison(unittest.TestCase):
    def test_three_kitty_layouts_produce_identical_pixels(self):
        pixels = bytes([255, 0, 5, 255, 32, 0, 60, 255])
        png = io.BytesIO()
        Image.frombytes("RGBA", (2, 1), pixels).save(png, format="PNG")
        header = b"a=T,f=32,s=2,v=1,m=1"
        for data in [
            message(header, pixels[:3]) + message(b"m=0", pixels[3:]),
            message(header) + message(b"m=1", pixels) + message(b"m=0"),
            message(b"a=T,f=100,m=0", png.getvalue()),
        ]:
            result = image_open.payload(data)
            self.assertEqual(result["rgba_sha256"], image_open.hashlib.sha256(pixels).hexdigest())
            self.assertEqual(result["wire_bytes"], len(data))
        with self.assertRaises(ValueError):
            image_open.payload(message(header, pixels) + message(b"m=0", b"extra"))

    def test_transfers_must_decode_to_exactly_one_complete_picture(self):
        pixels = bytes([255, 0, 5, 255, 32, 0, 60, 255])
        raw = message(b"a=T,f=32,s=2,v=1", pixels)
        rgb = message(b"a=T,f=24,s=2,v=1", pixels[:3]+pixels[4:7])
        packed = zlib.compress(pixels)
        head = b"a=T,f=32,o=z,s=2,v=1"
        for data in [rgb, message(head, packed)]:
            self.assertEqual(image_open.payload(data)["rgba_sha256"], image_open.payload(raw)["rgba_sha256"])
        for body in [packed[:-1], packed+b"!", packed+packed, zlib.compress(pixels*500), b"wrong"]:
            with self.assertRaises(ValueError):
                image_open.payload(message(head, body))

    def test_only_qualified_vector_changes_with_two_mattes_can_pass(self):
        a = Image.new("RGBA", (40, 40), (7, 81, 22, 255))
        b = a.copy()
        b.putpixel((3, 4), (8, 81, 22, 255))
        proof = raster_compare.compare(a, b)
        for scaled in (True, False):
            raster_compare.check(proof, a.size, proof["before"], proof["current"], scaled=scaled)
            for changed in [dict(black={"maximum": 255, "total": 255}),
                            dict(white={"maximum": 1, "total": 2000}),
                            dict(alpha_max=10), dict(current="0"*64), dict(width=55)]:
                with self.assertRaises(ValueError):
                    raster_compare.check({**proof, **changed}, a.size, proof["before"], proof["current"],
                                         scaled=scaled)
        row = dict(file="curves.svg", mode="kitty", antialias=proof, tools={
            k: dict(first=dict(width=40, height=40, rgba_sha256=proof[k])) for k in ("before","current")})
        image_open.check_picture(row)
        with self.assertRaises(ValueError):
            image_open.check_picture({**row, "file": "photo.png"})

    def test_frame_before_picture_does_not_stop_timer(self):
        receiver = Mock(fd=1)
        packets = [image_open.FRAME+b"\x1b_Ga=T,", b"f=32,m=0;AAAA"+image_open.END, image_open.FRAME]
        with patch("image_open.select.select", return_value=([1], [], [])), \
                patch("image_open.os.read", side_effect=packets):
            _, data = image_open.receive(receiver, True, True)
        self.assertEqual(data, b"".join(packets))

    def test_native_and_rgba_validation_and_wrong_dimensions(self):
        with tempfile.TemporaryDirectory() as tmp:
            source, output = Path(tmp)/"test.png", Path(tmp)/"pixels"
            pixels = Image.new("RGB", (8, 8), (4, 100, 251))
            pixels.save(source)
            output.write_bytes(pixels.tobytes())
            info = dict(width=8, height=8)
            native = run.validate(source, output, 1, "native", info)
            with self.assertRaises(ValueError):
                run.validate(source, output, 1, "image", info)
            output.write_bytes(pixels.convert("RGBA").tobytes())
            self.assertEqual(native["rgba_sha256"], run.validate(source, output, 1, "image", info)["rgba_sha256"])
            with self.assertRaises(ValueError):
                run.validate(source, output, 1, "image", dict(width=4, height=8))

    def test_new_filter_needs_old_geometry_and_both_renderers_on_both_backgrounds(self):
        checks = dict(unfiltered=.2, resvg_white=.7, resvg_dark=.1,
                      librsvg_white=0., librsvg_dark=.1)
        self.assertTrue(svg_icons.passes(.9, {}))
        self.assertTrue(svg_icons.passes(5.6, checks))
        self.assertFalse(svg_icons.passes(-1, checks))
        self.assertFalse(svg_icons.passes(1.1, {}))
        for key in checks:
            self.assertFalse(svg_icons.passes(1.1, {**checks, key: 1.001}))
            self.assertFalse(svg_icons.passes(1.1, {k: v for k, v in checks.items() if k != key}))

    def test_transparent_white_needs_a_second_background(self):
        clear = Image.new("RGBA", (2, 2), (255, 255, 255, 0))
        white = Image.new("RGBA", (2, 2), (255, 255, 255, 255))
        self.assertEqual(float(different(flatten(clear, 255), flatten(white, 255))), 0.)
        self.assertEqual(float(different(flatten(clear, 0), flatten(white, 0))), 100.)

    def test_font_substitution_requires_identical_rust_pixels_and_all_reference_checks(self):
        checks = dict(pinned_rust_changed=0., original_librsvg_white=0., original_librsvg_dark=.2,
                      pinned_haskell_white=.2, pinned_haskell_dark=.6,
                      pinned_resvg_white=.3, pinned_resvg_dark=.1)
        self.assertTrue(svg_icons.passes(2.1, checks))
        self.assertFalse(svg_icons.passes(2.1, {**checks, "pinned_rust_changed": .0001}))
        self.assertFalse(svg_icons.passes(2.1, {str(i): 0 for i in range(5)}))
        for key in checks:
            self.assertFalse(svg_icons.passes(2.1, {**checks, key: 1.01}))
            self.assertFalse(svg_icons.passes(2.1, {k:v for k,v in checks.items() if k != key}))

    def test_decoder_units_exclude_timing_of_output(self):
        medians = run.summarize([[2_000_000, 5_000_000, 4*1024], [4_000_000, 7_000_000, 6*1024]])
        self.assertEqual(medians, dict(ms=3., cpu_ms=6., peak_mib=5., q1_ms=2.5, q3_ms=3.5))


if __name__ == "__main__":
    unittest.main()
