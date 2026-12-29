//! SvgSpec filter graphs and robustness fixtures.
use super::*;
use crate::vector::{Blend, Filter, Op, Primitive as P, Source};
fn filters(src: &str) -> Vec<Filter> {
    groups(&picture(src))
        .into_iter()
        .flat_map(|g| g.filters.iter().cloned())
        .collect()
}
pub(super) fn run(t: &mut Checks) {
    let one = |s: &str| {
        format!("<filter id='f'>{s}</filter><rect width='1' height='1' filter='url(#f)'/>")
    };
    let blur = picture(
        "<filter id='f'><feGaussianBlur stdDeviation='2 3'/></filter><rect x='0' y='0' width='10' height='20' filter='url(#f)'/>",
    );
    let effects: Vec<_> = items(&blur.nodes)
        .into_iter()
        .filter_map(|i| match &i.node.op {
            Kind::Group(g) if !g.filters.is_empty() => Some((i.m, &*g.filters)),
            _ => None,
        })
        .collect();
    t.ok(
        4756,
        matches!(effects.as_slice(),[(matrix,[f])] if *matrix==Matrix::ID &&
        f.input==Source::Graphic && f.linear_rgb && f.region==Some(Rect::new(-1.,-2.,12.,24.))
        && matches!(f.op,P::Blur(p) if p==Point::new(2.,3.))),
    );
    let named = filters(
        "<filter id='f'><feOffset in='SourceAlpha' dx='2' dy='3' result='o'/><feFlood flood-color='red' flood-opacity='0.5'/><feComposite in2='o' operator='in' result='c'/><feMerge><feMergeNode in='c'/><feMergeNode in='SourceGraphic'/></feMerge></filter><rect width='10' height='10' filter='url(#f)'/>",
    );
    t.ok(4757,matches!(named.as_slice(),[a,b,c,d] if a.input==Source::Alpha &&matches!(a.op,P::Offset(p) if p==Point::new(2.,3.))
        && matches!(b.op,P::Flood([255,0,0,128])) && c.input==Source::Result(1)
        && matches!(c.op,P::Composite(Source::Result(0),Op::In))
        && matches!(&d.op,P::Merge(src) if src.as_slice()==[Source::Result(2),Source::Graphic])));
    let matrices = filters(&one(
        "<feColorMatrix type='saturate' values='0'/><feColorMatrix type='hueRotate' values='90'/><feColorMatrix type='luminanceToAlpha'/><feColorMatrix values='1 2'/>",
    ));
    let sizes: Vec<_> = matrices
        .iter()
        .map(|f| match f.op {
            P::Matrix(m) => m.len(),
            _ => 0,
        })
        .collect();
    let coefficient = matrices
        .first()
        .is_some_and(|f| matches!(f.op,P::Matrix(m) if (m[0]-0.213).abs()<1e-6));
    t.eq(4758, (sizes, coefficient), (vec![20; 4], true));
    let relative = filters(
        "<filter id='f' primitiveUnits='objectBoundingBox'><feGaussianBlur stdDeviation='0.1' x='0' width='0.5'/></filter><rect width='20' height='40' filter='url(#f)'/>",
    );
    t.ok(4759,matches!(relative.as_slice(),[f] if f.region.is_some_and(|r|r.x==0.&& r.w==10.)&& matches!(f.op,P::Blur(p) if p==Point::new(2.,4.))));
    let srgb = filters(
        "<filter id='f' color-interpolation-filters='sRGB'><feGaussianBlur stdDeviation='1'/></filter><rect width='1' height='1' filter='url(#f)'/>",
    );
    t.ok(4760, matches!(srgb.as_slice(),[f] if !f.linear_rgb));
    let shadow = filters(&one(
        "<feDropShadow dx='1' dy='1' stdDeviation='1' flood-color='blue'/><feBlend in2='SourceGraphic' mode='multiply'/>",
    ));
    t.ok(4761,matches!(shadow.as_slice(),[a,b] if matches!(a.op,P::Shadow(x,y,BLUE) if x==Point::new(1.,1.)&&y==x) && matches!(b.op,P::Blend(_,Blend::Multiply))));
    let transfer = filters(&one(
        "<feComponentTransfer><feFuncR type='linear' slope='2' intercept='0.1'/><feFuncA type='table' tableValues='1 0'/></feComponentTransfer>",
    ));
    // Rust precomputes a transfer table. Check the reference linear map
    // at every representable component, allowing half a quantisation step.
    t.ok(4762,matches!(transfer.as_slice(),[f] if matches!(&f.op,P::Transfer(lut) if (0..256).all(|i|{
        let v=i as u8;
        (lut[0][i] as f64 - (2.*i as f64+25.5).min(255.)).abs()<=0.5 && lut[1][i]==v && lut[2][i]==v && lut[3][i]==255-v
    }))));
    let unsupported = picture(&one("<feTurbulence baseFrequency='0.1'/>"));
    t.eq(
        4763,
        (
            groups(&unsupported)
                .iter()
                .filter(|g| g.clip.is_none())
                .count(),
            fills(&unsupported).len(),
            unsupported
                .warnings
                .iter()
                .any(|n| n.contains("feTurbulence")),
        ),
        (0, 1, true),
    );
    let bg = picture(&one("<feBlend in2='BackgroundImage'/>"));
    t.eq(
        4764,
        (
            fills(&bg).len(),
            bg.warnings.iter().any(|n| n.contains("BackgroundImage")),
        ),
        (1, true),
    );
    t.ok(
        4765,
        fills(&picture("<rect width='1' height='1' filter='url(#nope)'/>")).is_empty(),
    );
    t.ok(
        4766,
        fills(&picture(
            "<filter id='f'/><rect width='1' height='1' filter='url(#f)'/>",
        ))
        .is_empty(),
    );
    t.eq(
        4767,
        filters("<rect width='10' height='10' style='filter: blur(2px) grayscale(1)'/>").len(),
        2,
    );
    // One Rust group applies its filters before its clip. Also verify that
    // the blur did not leak any pixels outside the 5x5 clipping rectangle.
    let clipped = picture(
        "<clipPath id='c'><rect width='5' height='5'/></clipPath><filter id='f'><feGaussianBlur stdDeviation='1'/></filter><rect width='10' height='10' filter='url(#f)' clip-path='url(#c)'/>",
    );
    let im = crate::vector::render(&clipped, 12, 12, Matrix::ID, [0; 4], &|| false)
        .unwrap()
        .image;
    t.ok(4768,matches!(structure::body(&clipped),[n] if matches!(&n.op,Kind::Group(g) if g.clip.is_some() && !g.filters.is_empty())) && im.pixels[4*12+4][3]>200 && im.pixels.iter().enumerate().all(|(i,p)|p[3]==0 || i/12<5 && i%12<5));
    hostile(t);
}

fn hostile(t: &mut Checks) {
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        time::Instant,
    };
    let face = text::square();
    let parse_bytes = |raw: &[u8]| {
        let decoded = super::super::decode(raw)?;
        super::super::parse_with_fonts(&decoded, &|_| None, &|_, _, _| Some(face.clone()), &|| {
            false
        })
    };
    let force =
        |b: &[u8]| catch_unwind(AssertUnwindSafe(|| format!("{:?}", parse_bytes(b)).len())).is_ok();
    let fixtures: [&[u8]; 3] = [
        include_bytes!("../data/svg/fuzz1.svg"),
        include_bytes!("../data/svg/fuzz2.svg"),
        include_bytes!("../data/svg/fuzz3.svg"),
    ];
    let (mut safe, mut intact) = (true, true);
    for data in fixtures {
        intact &= parse_bytes(data).is_ok();
        for n in (0..=data.len()).step_by(7) {
            safe &= force(&data[..n]);
        }
        let mut v = data.to_vec();
        for (i, bit) in (0..data.len())
            .step_by(13)
            .zip([0, 1, 3, 5, 7].into_iter().cycle())
        {
            v[i] ^= 1 << bit;
            safe &= force(&v);
            v[i] ^= 1 << bit;
        }
    }
    t.ok(4769, safe);
    t.ok(4770, intact);
    let mut junk = vec![
        vec![],
        b"<svg".to_vec(),
        b"<svg xmlns='http://www.w3.org/2000/svg' width='1e400' height='5'/>".to_vec(),
        b"<svg width='NaN' height='5'/>".to_vec(),
        vec![31, 139],
        vec![255; 1000],
    ];
    for s in [
        &format!("{}g>", "<".repeat(300)) as &str,
        &format!("<path d='M0 0{}'/>", " l1 1".repeat(20000)),
        &format!("{}<rect width='1' height='1'/>", "<g>".repeat(2000)),
        &format!(
            "<style>{}</style><rect class='a' width='1' height='1'/>",
            ".a{fill:red}".repeat(20000)
        ),
        "<linearGradient id='a' href='#b'/><linearGradient id='b' href='#a'/><rect width='1' height='1' fill='url(#a)'/>",
        "<mask id='m' mask='url(#m)'><rect width='1' height='1'/></mask><rect width='1' height='1' mask='url(#m)'/>",
        "<clipPath id='c' clip-path='url(#c)'><rect width='1' height='1'/></clipPath><rect width='1' height='1' clip-path='url(#c)'/>",
        "<marker id='m'><path d='M0 0 L1 1' marker-end='url(#m)'/></marker><path d='M0 0 L1 1' marker-end='url(#m)'/>",
        "<filter id='f' href='#f'><feOffset/></filter><rect width='1' height='1' filter='url(#f)'/>",
        "<image width='1' height='1' href='data:image/svg+xml;base64,PHN2ZyB4bWxucz0naHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmcnIHdpZHRoPScxJyBoZWlnaHQ9JzEnLz4='/>",
    ] {
        junk.push(wrap(s).into_bytes());
    }
    let start = Instant::now();
    let mut ok = true;
    for bytes in junk {
        ok &= force(&bytes);
    }
    let elapsed = start.elapsed();
    t.ok(4771, ok);
    t.ok(4772, elapsed.as_secs() < 20);
    let nested = wrap(
        "<image width='10' height='10' href='data:image/svg+xml;base64,PHN2ZyB4bWxucz0naHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmcnIHdpZHRoPScxJyBoZWlnaHQ9JzEnPjxyZWN0IHdpZHRoPScxJyBoZWlnaHQ9JzEnLz48L3N2Zz4='/>",
    );
    t.eq(
        4773,
        parse(nested.as_bytes()).map(|s| fills(&s).len()),
        Ok(1),
    );
}
