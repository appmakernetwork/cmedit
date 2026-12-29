//! Cmedit.VtGfxSpec and SixelSpec cases. Include the original palette
//! fixture so these checks work in an offline, standalone checkout.
use super::*;
use crate::{dialog::Rect, encoding::base64, vt::Event};
fn term() -> Vt {
    let mut v = Vt::new(10, 40, 100);
    v.set_host(Some((10, 20)), true);
    v
}
fn send(v: &mut Vt, header: &str, bytes: &[u8]) -> Vec<Event> {
    let mut s = format!("\x1b_G{header};");
    base64(bytes, &mut s);
    s.push_str("\x1b\\");
    v.feed(s.as_bytes())
}
fn reply(s: &str) -> Vec<Event> {
    vec![Event::Reply(format!("\x1b_G{s}\x1b\\").into_bytes())]
}

#[test]
fn sixel_bytes_match_the_independent_png_and_limits_are_checked_first() {
    let img =
        crate::formats::image::read(include_bytes!("../../../tests/fixtures/vt/pal.png")).unwrap();
    let packet = include_bytes!("../../../tests/fixtures/vt/pal.six");
    for n in [1, 2, 7, 40, packet.len()] {
        let mut v = term();
        for part in packet.chunks(n) {
            v.feed(part);
        }
        let cells = v.pictures(0);
        assert_eq!(cells.len(), 1);
        assert_eq!(cells[0].picture.rgba, img.pixels.as_flattened());
        assert_eq!((cells[0].picture.width, cells[0].picture.height), (37, 23));
    }
    for body in [
        "",
        "!5?",
        "!99999999~",
        "\"1;1;5000;5000",
        "!10001~",
        &"!10000~$".repeat(80),
    ] {
        let mut v = term();
        v.feed(format!("\x1bPq{body}\x1b\\").as_bytes());
        assert_eq!(v.pictures.bytes, 0, "{body}");
    }
}

#[test]
fn sixel_colors_transparency_band_height_and_erase_rules() {
    let mut v = term();
    v.feed(b"\x1bP0;1q\"1;1;4;6#1;1;120;50;100~@$#1;1;0;50;100?}\x1b\\");
    let p = v.pictures(0)[0].picture;
    assert_eq!((p.width, p.height), (4, 6));
    for y in 0..6 {
        let offset = y * 4 * 4;
        let (red, blue, empty) = (&[255, 0, 0, 255], &[0, 0, 255, 255], &[0; 4]);
        assert_eq!(&p.rgba[offset..offset + 4], red);
        assert_eq!(
            &p.rgba[offset + 4..offset + 8],
            if y == 0 { red } else { blue }
        );
        assert_eq!(&p.rgba[offset + 8..offset + 12], empty);
    }
    v.feed(b"\x1b[HX");
    assert_eq!(v.pictures.bytes, 0);
    v.feed(b"\x1b[?8452h\x1bPq#1026!20~-!20~-!20~-!20~\x1b\\");
    assert_eq!(v.cursor(), Some((1, 3)));
    assert_eq!(&v.pictures(0)[0].picture.rgba[..4], &[204, 33, 33, 255]);
    v.feed(b"\x1b[?80h\x1b[5;4H\x1bPq#15!0@-\x1b\\");
    let visible = v.pictures(0);
    assert_eq!(v.cursor(), Some((4, 3)));
    assert_eq!((visible[1].top, visible[1].place.col), (0, 0));
    assert_eq!(visible[1].picture.rgba, [204, 204, 204, 255]);
}

#[test]
fn fragments_cannot_open_files_or_corrupt_the_next_transmission() {
    let mut v = term();
    assert_eq!(
        send(&mut v, "a=q,t=s,i=12", b"/test"),
        reply("i=12;EINVAL:unsupported transmission medium")
    );
    assert!(send(&mut v, "a=T,t=f,i=12,m=1", b"/test").is_empty());
    assert_eq!(
        send(&mut v, "m=0", b"data"),
        reply("i=12;EINVAL:unsupported transmission medium")
    );
    assert!(send(&mut v, "a=q,t=t,q=2,i=12", b"/test").is_empty());
    assert_eq!(
        send(&mut v, "a=T,s=5000,v=5000,i=3", b"x"),
        reply("i=3;EFBIG:image too large")
    );
    assert_eq!(
        send(&mut v, "a=T,f=100,i=4", b"GIF89a"),
        reply("i=4;EBADPNG:not a PNG image")
    );
    assert_eq!(
        send(&mut v, "a=T,s=1,v=1,i=4,U=1", b"RGBA"),
        reply("i=4;EINVAL:unicode placeholders are not supported")
    );
    assert!(send(&mut v, "a=T,i=4,s=3,v=3,m=1", b"xxxx").is_empty());
    assert!(v.feed(b"\x1b_Gm=1;!!!!\x1b\\").is_empty());
    assert_eq!(
        send(&mut v, "m=0", b"xxxx"),
        reply("i=4;EINVAL:bad base64 data")
    );
    assert_eq!(v.pictures.bytes, 0);
    assert!(send(&mut v, "a=T,s=3,v=3,i=4,m=1", &[38; 16]).is_empty());
    assert_eq!(send(&mut v, "m=0", &[14; 20]), reply("i=4;OK"));
    let image = v.pictures(0)[0].picture;
    assert_eq!(image.rgba, [vec![38; 16], vec![14; 20]].concat());
    assert_eq!(
        send(&mut v, "a=T,f=24,s=2,v=1,i=4", b"abcdef"),
        reply("i=4;OK")
    );
    assert_eq!(v.pictures(0).len(), 1);
    assert_eq!(v.pictures(0)[0].picture.rgba, b"abc\xffdef\xff");
    v.set_host(Some((8, 16)), false);
    assert!(v.pictures(0).is_empty());
    assert!(send(&mut v, "a=q,i=4,s=1,v=1", b"RGBA").is_empty());
}

#[test]
fn placement_crops_offsets_half_blocks_and_sixel_pieces() {
    let mut v = term();
    let red = [255, 0, 0, 255].repeat(25 * 30);
    send(&mut v, "a=T,s=25,v=30,i=7,X=6,Y=15", &red);
    let shown = v.pictures(0);
    let r = shown[0].place.region;
    assert_eq!((r.cols, r.rows, r.offset), (4, 3, (6, 15)));
    assert_eq!(shown[0].half(0, 0, false), None);
    assert_eq!(shown[0].half(0, 0, true), Some(0xff0000));
    assert_eq!(v.cursor(), Some((2, 4)));
    v.feed(b"\x1b[2J\x1b[H");
    assert_eq!(
        send(&mut v, "a=p,i=7,p=5,c=5,z=-9999999999", b""),
        reply("i=7,p=5;OK")
    );
    let p = v.pictures(0)[0].place;
    assert_eq!((p.region.cols, p.region.rows, p.z), (5, 3, i32::MIN));
    assert_eq!(
        send(&mut v, "a=p,i=7,x=25", b""),
        reply("i=7;EINVAL:empty source rectangle")
    );
    v.feed(b"\x1b[2J\x1b[1;3H\x1bPq\"1;1;25;30#1~\x1b\\");
    let pieces = |v: &Vt, cell| {
        let mut out = vec![];
        v.pictures(0)[0].pieces(cell, (40, 10), |p| {
            out.push(p);
            true
        });
        out
    };
    assert_eq!(pieces(&v, (20, 40))[0].dest, (50, 60));
    v.feed(b"\x1b[1;4Ha");
    let pieces = pieces(&v, (10, 20));
    assert_eq!(pieces.len(), 3);
    assert_eq!(
        pieces[1].src,
        Rect {
            x: 20,
            y: 0,
            w: 5,
            h: 20
        }
    );
    assert_eq!(
        pieces[2].cells,
        Rect {
            x: 2,
            y: 1,
            w: 3,
            h: 1
        }
    );
    v.feed(b"\x1b[H\x1b[K\x1b[2;1H\x1b[K");
    assert!(v.pictures(0).is_empty());
}

#[test]
fn placements_are_distinct_from_pixels_and_zero_never_names_anonymous_pictures() {
    let mut v = term();
    assert_eq!(
        send(&mut v, "a=t,s=1,v=1,I=42", b"RGBA"),
        reply("i=1,I=42;OK")
    );
    send(&mut v, "a=p,I=42,p=1", b"");
    send(&mut v, "a=p,I=42,p=2", b"");
    send(&mut v, "a=p,i=1,p=2,z=2", b"");
    send(&mut v, "a=T,s=1,v=1", b"AAAA");
    v.feed(b"\x1bPq~\x1b\\");
    for how in ["d=i", "d=n", "d=r,x=0,y=0"] {
        send(&mut v, &format!("a=d,{how}"), b"");
        assert_eq!(v.pictures(0).len(), 4);
    }
    send(&mut v, "a=d,d=n,I=42,p=1", b"");
    assert_eq!(v.pictures(0)[0].place.pid, 2);
    send(&mut v, "a=d,d=z,z=2", b"");
    assert_eq!(v.pictures(0).len(), 2);
    v.feed(b"\x1b[2J");
    assert_eq!(v.pictures.images.len(), 1);
    send(&mut v, "a=d,d=A", b"");
    assert_eq!(v.pictures.bytes, 0);
    assert_eq!(
        send(&mut v, "a=p,i=1", b""),
        reply("i=1;ENOENT:image not found")
    );
}

#[test]
fn absolute_anchors_and_region_extremes_do_not_revive_deleted_layers() {
    let mut v = term();
    send(&mut v, "a=T,s=1,v=1,c=4,r=6,i=10,C=1", b"RGBA");
    v.feed(b"\x1b[10;1H\n\n\n");
    assert!(v.pictures(0)[0].top == -3 && v.pictures(3)[0].top == 0);
    v.feed(b"\x1b[?1049h\x1b[3;1H");
    send(&mut v, "a=p,i=10,c=4,r=6,C=1", b"");
    v.feed(b"\x1b[10;1H\n\n\n");
    assert_eq!(v.pictures(0)[0].top, -1);
    v.feed(b"\x1b[5S\x1b[5T");
    assert!(v.pictures(0).is_empty());
    v.feed(b"\x1b[?1049l");
    assert_eq!(v.pictures(0)[0].top, -3);
    v.feed(b"\x1b[3J");
    assert!(v.pictures(0).is_empty());
    v.feed(b"\x1b[1;9r\x1b[3;1H");
    send(&mut v, "a=p,i=10,c=4,r=4,C=1", b"");
    let h = v.history_len();
    v.feed(b"\x1b[9;1H\n\n\n");
    assert_eq!(v.pictures(0)[0].top, -1);
    assert_eq!(v.history_len(), h);
    v.feed(b"\n\n\n");
    assert!(v.pictures(0).is_empty());
}

#[test]
fn cap_images_placements_and_per_frame_work() {
    let mut v = term();
    for i in 1..=MAX_PICTURES + 20 {
        send(&mut v, &format!("a=t,i={i},s=1,v=1,q=2"), b"RGBA");
    }
    assert_eq!(v.pictures.images.len(), MAX_PICTURES);
    assert!(!v.pictures.ids.contains_key(&20) && v.pictures.ids.contains_key(&21));
    for i in 1..=MAX_PLACES + 7 {
        send(&mut v, &format!("a=p,i=21,p={i},c=40,r=10,C=1,q=2"), b"");
    }
    assert_eq!(v.pictures.places.len(), MAX_PLACES);
    assert_eq!(
        v.pictures(0)
            .iter()
            .map(|v| v.place.pid)
            .collect::<Vec<_>>(),
        [1030, 1031]
    );
    v.feed(b"\x1bc");
    assert!(v.pictures(0).is_empty());
    assert_eq!(v.pictures.bytes, 0);
}

#[test]
fn store_budget_evicts_whole_images_and_their_placements() {
    let mut v = term();
    for id in 1..=7 {
        let width = 4096;
        let height = 1024;
        let image = Picture::new(width, height, vec![0; width * height * 4]);
        v.pictures.insert(image, id, 0);
        send(&mut v, &format!("a=p,i={id},c=1,r=1,C=1"), b"");
        assert!(v.pictures.bytes <= STORE_BYTES);
    }
    assert_eq!(v.pictures.bytes, STORE_BYTES);
    assert_eq!(v.pictures.images.len(), 6);
    assert_eq!(v.pictures.places.len(), 6);
    assert!(!v.pictures.ids.contains_key(&1));
    send(&mut v, "a=d,d=R,x=0,y=7", b"");
    assert!(v.pictures.ids.is_empty() && v.pictures.images.is_empty());
    assert_eq!(v.pictures.bytes, 0);
}

#[test]
fn chunk_boundaries_do_not_change_scroll_damage_or_reply_order() {
    let mut script = Vec::new();
    let mut seed = 0x520dadusize;
    let ops: &[&[u8]] = &[
        b"\x1b[2;8r\x1b[8;1H",
        b"\x1b[3S",
        b"\x1b[4T",
        b"\x1b[2L",
        b"\x1b[1M",
        b"\x1bM",
        b"\x1b[r",
        b"\x1b[10;1H\n\n\n",
        b"\x1b[2;1H",
        b"\x1b[2K",
        b"\x1b[1J",
        b"\x1b[3J",
        b"\rtext",
        b"\x1b[?1049h",
        b"\x1b[?1049l",
        b"\x1bPq\"1;1;30;60#1!30~\x1b\\",
        b"\x1b_Ga=T,f=32,i=5,s=1,v=1,r=4,c=2,C=1;/wAA/w==\x1b\\",
        b"\x1b_Ga=p,i=5,c=4,r=3\x1b\\",
        b"\x1b[6n",
        b"\xc2\x90q~\xc2\x9c",
    ];
    let run = |packet: &[u8], chunk: usize| {
        let mut v = term();
        let replies: Vec<_> = packet.chunks(chunk).flat_map(|part| v.feed(part)).collect();
        let layers = [0, 5, 50].map(|back| {
            v.pictures(back)
                .iter()
                .map(|layer| {
                    let p = layer.place;
                    (layer.top, p.col, p.key, p.image, p.erased.clone())
                })
                .collect::<Vec<_>>()
        });
        (v.cursor(), v.all_text(), replies, layers)
    };
    for _ in 0..12 {
        script.clear();
        for _ in 0..150 {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            script.extend_from_slice(ops[(seed >> 16) % ops.len()]);
        }
        assert_eq!(run(&script, script.len()), run(&script, 1));
    }
}
