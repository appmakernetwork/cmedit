//! Timed and adversarial PdfRenderSpec cases. Rust builds the nodes eagerly.
//! Count every use of a shared subscene, with a hard cap on that walk too.
use super::*;
const LIMIT: Duration = Duration::from_secs(20);
fn walk(nodes: &[Node], n: &mut usize) -> usize {
    let mut depth = 0;
    for node in nodes {
        if *n > 5_000_000 {
            break;
        }
        *n += 1;
        match &node.op {
            Kind::Group(g) => {
                if let Some((mask, _)) = &g.mask {
                    walk(mask, n);
                }
                depth = depth.max(1 + walk(&g.children, n))
            }
            Kind::Fill(_, Brush::Pattern { items, .. }, _) => {
                walk(items, n);
            }
            _ => (),
        }
    }
    depth
}
fn timed(data: &[u8]) -> Option<(Scene, usize, usize)> {
    let start = Instant::now();
    let stop = || start.elapsed() >= LIMIT;
    let sc = Pdf::open_checked(data.to_vec(), &stop)
        .ok()?
        .render(0, &|_, _, _| None, &stop)
        .ok()?;
    let mut n = 0;
    let depth = walk(&sc.nodes, &mut n);
    (!stop()).then_some((sc, n, depth))
}
fn limits(t: &mut Checks) {
    t.eq(
        5304,
        read(fixture!("ranges")).map(|r| r.export().text().into_owned()),
        Ok("ABC Da\nbcE\n\n".to_owned()),
    );
    let start = Instant::now();
    let stop = || start.elapsed() >= LIMIT;
    let (len, b) = allocation::measure(|| {
        crate::formats::pdf::read_owned(fixture!("bombDoc").to_vec(), &stop)
            .map(|r| r.export().text().len())
    });
    t.ok(5305, len.is_ok() && !stop() && b.allocated < 2_000_000_000);
    for (id, data) in [(5306, fixture!("bomb")), (5308, fixture!("t3bomb"))] {
        let result = timed(data);
        t.ok(
            id,
            result
                .as_ref()
                .is_some_and(|(s, _, _)| note(s, "too complex")),
        );
        t.ok(id + 1, result.is_some_and(|(_, n, _)| n <= 2_000_000));
    }
    let s = render(fixture!("honest"));
    t.eq(
        5310,
        (note(&s, "too complex"), groups(&s).len()),
        (false, 50),
    );
    let wide = timed(fixture!("wide"));
    t.ok(
        5311,
        wide.is_some_and(
            |(s, _, _)| matches!(groups(&s).as_slice(),[(m,_)]if close(origin(*m),100.,50.)),
        ),
    );
    let clips = doc(
        "",
        "0 0 100 100 re W n 1 0 0 rg 1 1 2 2 re f ".repeat(20_000),
        vec![],
    );
    t.eq(
        5312,
        timed(&clips).map(|(s, _, depth)| (note(&s, "clipping ignored"), depth <= 300)),
        Some((true, true)),
    );
    let masks = render(fixture!("masks"));
    let keys = groups(&masks)
        .into_iter()
        .filter_map(|(_, g)| {
            g.mask
                .as_ref()
                .map(|(m, _)| (&**m, m.first().and_then(solid)))
        })
        .collect::<Vec<_>>();
    t.ok(
        5313,
        matches!(keys.as_slice(),[(a,Some(BLACK)),(b,Some(WHITE))]if !std::ptr::eq(*a,*b)),
    );
    t.eq(
        5314,
        colors(&render(fixture!("inherit")).nodes),
        [WHITE, RED, GREEN],
    );
    let locked = render(fixture!("locked"));
    let ink = all(&locked.nodes)
        .into_iter()
        .filter_map(|(_, n)| match &n.op {
            Kind::Fill(_, Brush::Pattern { items, .. }, _) => Some(colors(items)),
            _ => None,
        })
        .flatten()
        .collect::<Vec<_>>();
    t.eq(5315, ink, [BLUE]);
    let inline = render(fixture!("inl"));
    let fills = all(&inline.nodes)
        .into_iter()
        .filter_map(|(_, n)| match &n.op {
            Kind::Fill(p, ..) => Some(format!("{p:?}")),
            _ => None,
        })
        .collect::<std::collections::BTreeSet<_>>();
    t.eq(5316, fills.len(), 3);
    let n = timed(fixture!("patches")).map(|(s, _, _)| {
        all(&s.nodes)
            .iter()
            .map(|(_, n)| match &n.op {
                Kind::Mesh(ts) => ts.len(),
                Kind::RampMesh(ts, _) => ts.len(),
                _ => 0,
            })
            .sum::<usize>()
    });
    t.ok(5317, matches!(n, Some(1..=40_000)));
}
fn fuzz(t: &mut Checks) {
    let (s, _) = metered(
        doc("", "1 0 0 rg 0 0 10 10 re f ".repeat(200), vec![]),
        Some(300),
    );
    t.ok(5395, note(&s, "truncated") && !colors(&s.nodes).is_empty());
    let body = "q ".repeat(2000) + "Q Q Q 1 0 0 rg 0 0 1 1 re f" + &" Q".repeat(3000);
    let q = render(doc("", body, vec![]));
    // Ignore the extra coordinate-space node in the Rust page wrapper.
    t.ok(5396, all(&q.nodes).len().saturating_sub(1) >= 3);
    let bytes = [fixture!("fuzz1"), fixture!("fuzz2")];
    let supply = face();
    let exercise = |data: Vec<u8>| {
        // Truncated files can legitimately fail at either stage.
        if let Ok(s) =
            Pdf::open(data).and_then(|f| f.render(0, &|_, _, _| Some(supply.clone()), &|| false))
        {
            let mut n = 0;
            walk(&s.nodes, &mut n);
            std::hint::black_box((n, s.retained_bytes(), s.warnings));
        }
    };
    let mut tried = 0;
    for b in bytes {
        for len in (0..=b.len()).step_by(7) {
            exercise(b[..len].to_vec());
            tried += 1;
        }
        for j in 1..=300 {
            let i = (j * 7919) % (8 * b.len());
            let mut variant = b.to_vec();
            variant[i / 8] ^= 1 << (i % 8);
            exercise(variant);
            tried += 1;
        }
    }
    t.eq(
        5397,
        tried,
        bytes.iter().map(|b| b.len() / 7 + 1 + 300).sum::<usize>(),
    );
}
pub(super) fn run(t: &mut Checks) {
    limits(t);
    fuzz(t);
}
