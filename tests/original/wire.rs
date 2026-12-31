//! GfxTransportSpec stills and two-frame animation wire output.
use super::{DELETE, Image, Packed, Placement, Protocol, Transport, Upload, transport};
use crate::{
    formats::inflate::original::{compress, noise},
    original::{Checks, editor::editor, image_view::blank},
};
struct Local(usize);
impl transport::Local for Local {
    fn prepare(&mut self, _: usize, _: usize) -> bool {
        true
    }
    fn store(&mut self, _: &[u8]) -> Option<(char, &str)> {
        self.0 += 1;
        Some((
            's',
            match self.0 {
                1 => "/cm-1-a-0",
                2 => "/cm-1-a-1",
                _ => "/cm-42-ff-7",
            },
        ))
    }
}
fn tx(local: Option<&mut dyn transport::Local>, zlib: bool) -> Transport<'_> {
    Transport {
        local,
        zlib,
        stats: Default::default(),
        mode: "",
    }
}
fn place(x: usize, y: usize, w: usize, h: usize) -> Placement {
    Placement {
        protocol: Protocol::Kitty,
        vector: false,
        frame: 0,
        photo: None,
        upload: Upload::Still,
        doc: 1,
        generation: 0,
        overlay: 0,
        drag: None,
        x,
        y,
        w,
        h,
        cell_w: 1,
        cell_h: 1,
        pan_x: 0,
        pan_y: 0,
        full_w: w,
        full_h: h,
    }
}
fn animation(upload: Upload, ms: u32, local: bool, zlib: bool, prepared: bool) -> String {
    let mut e = editor("");
    let mut img = blank(4, 4, "GIF");
    img.pixels.fill([0xab; 4]);
    e.doc_mut()
        .load_frames(vec![(img.clone(), ms), (img.clone(), ms)]);
    let mut backing = Local(0);
    let mut writer = tx(if local { Some(&mut backing) } else { None }, zlib);
    let p = Placement {
        upload,
        ..place(1, 1, 10, 5)
    };
    let mut s = String::new();
    if prepared {
        // GfxTransportSpec supplies KpRaw or an explicit KpZlib for both
        // frames, independently of the automatic compression threshold.
        let bytes = if zlib {
            Packed::Zlib(compress(img.pixels.as_flattened()).into())
        } else {
            Packed::Raw
        };
        p.draw_frames(
            (img.width, img.height),
            [(&img, ms, &bytes), (&img, ms, &bytes)].into_iter(),
            &mut writer,
            &mut s,
            None,
        );
    } else {
        p.draw_animation(&img, &e, &mut writer, &mut s, None);
    }
    s
}
fn picture(img: &Image, area: (usize, usize, usize, usize), writer: &mut Transport<'_>) -> String {
    let (row, col, w, h) = area;
    let mut p = place(col, row, w, h);
    p.photo = Some(crate::document::photo::Placement {
        area: crate::dialog::Rect {
            x: col,
            y: row,
            w,
            h,
        },
        source: crate::dialog::Rect {
            x: 0,
            y: 0,
            w: img.width,
            h: img.height,
        },
        pixels: (img.width, img.height),
    });
    let mut out = String::from(DELETE);
    p.draw_base(img, &Packed::Raw, writer, &mut out);
    out
}
pub(crate) fn run(t: &mut Checks) {
    let placed = picture(&blank(2, 2, "PNG"), (2, 3, 10, 5), &mut tx(None, false));
    t.eq(
        2784,
        [
            placed.starts_with("\x1b_Ga=d,d=A\x1b\\"),
            placed.contains("a=T,f=32"),
            placed.contains("m=0"),
        ],
        [true; 3],
    );
    for (id, w, h, size, rgba) in [
        (5452, 4, 4, (4, 4), [0xab; 4]),
        (5453, 80, 25, (40, 20), [1, 2, 3, 255]),
    ] {
        let mut img = blank(w, h, "PNG");
        img.pixels.fill(rgba);
        let streamed = picture(&img, (1, 2, size.0, size.1), &mut tx(None, false));
        let mut raw = String::new();
        transport::chunks(&mut raw, img.pixels.as_flattened(), false);
        t.ok(
            id,
            streamed.ends_with(&format!("{raw}\x1b8"))
                && streamed.contains(&format!("s={w},v={h},c={},r={},", size.0, size.1)),
        );
    }
    let local = picture(
        &blank(800, 600, "PNG"),
        (2, 3, 100, 50),
        &mut tx(Some(&mut Local(2)), false),
    );
    t.eq(
        5454,
        [
            local.contains("a=T,f=32,t=s,i=1,q=2,s=800,v=600,c=100,r=50;"),
            !local.contains("o=z"),
            !local.contains("m=1"),
            local.len() < 128,
        ],
        [true; 4],
    );
    let bytes = noise(5000, 0x99887766);
    let z = compress(&bytes);
    let mut msg = String::new();
    let mut img = blank(50, 25, "PNG");
    img.pixels.as_flattened_mut().copy_from_slice(&bytes);
    place(1, 1, 20, 10).kitty_payload(
        &img,
        (50, 25),
        &Packed::Zlib(z.clone().into()),
        transport::Command::Display(20, 10),
        &mut tx(None, true),
        &mut msg,
    );
    let chunks = msg
        .trim_end_matches("\x1b\\")
        .split("\x1b\\\x1b_G")
        .collect::<Vec<_>>();
    let payload = chunks
        .iter()
        .filter_map(|s| s.split_once(';').map(|(_, body)| body))
        .collect::<Vec<_>>();
    t.ok(
        5455,
        msg.starts_with("\x1b_Ga=T,f=32,i=1,q=2,o=z,s=50,v=25,c=20,r=10,")
            && chunks.len() >= 2
            && chunks[0].contains("m=1;")
            && chunks.last().unwrap().contains("m=0;")
            && payload.iter().all(|s| s.len() <= 4096)
            && crate::encoding::decode64(&payload.concat()).as_ref() == Some(&z),
    );
    for (id, upload) in [(5456, Upload::Native), (5459, Upload::Swap)] {
        let raw = animation(upload, 100, false, false, true);
        let direct = animation(upload, 100, false, false, false);
        t.ok(
            id,
            !raw.is_empty() && raw == direct && raw.matches("m=0;").count() == 2,
        );
    }
    let native = animation(Upload::Native, 100, true, false, true);
    t.eq(
        5457,
        (
            native.contains("a=T,f=32,t=s,i=1,q=2,s=4,v=4,c=10,r=5;"),
            native.contains("a=f,i=1,f=32,t=s,q=2,s=4,v=4,z=100;"),
            native.matches(",t=s,").count(),
        ),
        (true, true, 2),
    );
    let native = animation(Upload::Native, 80, false, true, true);
    t.ok(
        5458,
        native.contains("a=T,f=32,i=1,q=2,o=z,s=4,v=4,c=10,r=5,m=0;")
            && native.contains("a=f,i=1,f=32,q=2,o=z,s=4,v=4,z=80,m=0;"),
    );
    let swap = animation(Upload::Swap, 100, true, false, true);
    t.eq(
        5460,
        (
            swap.contains("a=t,f=32,t=s,q=2,i=1,s=4,v=4;"),
            swap.contains("a=t,f=32,t=s,q=2,i=2,s=4,v=4;"),
            swap.matches(",t=s,").count(),
        ),
        (true, true, 2),
    );
    let swap = animation(Upload::Swap, 80, false, true, true);
    t.ok(
        5461,
        (1..=2).all(|i| swap.contains(&format!("a=t,f=32,q=2,o=z,i={i},s=4,v=4,m=0;"))),
    );
    brush::run(t);
}
pub(crate) fn image_placed(e: &crate::editor::Editor) -> bool {
    super::Placement::active(e).is_some()
}

pub(crate) fn dimensions(e: &crate::editor::Editor) -> Option<((usize, usize), (usize, usize))> {
    let p = Placement::active(e)?;
    let rect = p.native_rect();
    Some(((rect.w, rect.h), p.raster_size()))
}

/// Same sprite selection and clipping as the native compositor.
pub(crate) fn marks(e: &crate::editor::Editor) -> Vec<(&'static str, usize, crate::dialog::Rect)> {
    use super::{Icon, Sprites};
    let (Some(p), Some(img), Some(edit)) = (
        Placement::active(e),
        e.overlay_image(),
        e.doc().picture.as_deref(),
    ) else {
        return vec![];
    };
    Sprites::native(e, p, img, edit)
        .into_iter()
        .map(|(icon, rect, _, _)| match icon {
            Icon::Ring(d) => ("ring", d, rect),
            Icon::Cross => ("cross", 0, rect),
            Icon::Caret(h, _) => ("caret", h, rect),
            Icon::Stamp(d, ..) => ("stamp", d, rect),
        })
        .collect()
}

#[path = "brush.rs"]
pub(crate) mod brush;
