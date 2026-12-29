//! TermStatsSpec control-protocol vectors. Test the pure framing code,
//! including the same 4,000 deterministic mutations. No sockets are used.
use super::Checks;
use crate::control::{self, CLOSED, Content, ERROR, OK, Request, check_response, frame_len};

fn open(p: &str, line: Option<usize>, wait: bool) -> Request {
    Request {
        content: Content::Open(p.into(), line),
        wait,
    }
}
fn text(title: &str, s: String, wait: bool) -> Request {
    Request {
        content: Content::Text(title.into(), s),
        wait,
    }
}
fn next(mut x: u64) -> u64 {
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    x.wrapping_mul(2685821657736338717)
}
fn frame(seed: u64, rs: &[Vec<u8>]) -> Vec<u8> {
    let mut rnd =
        std::iter::successors(Some(next(seed)), |&s| Some(next(s))).map(|x| (x >> 33) as usize);
    let mut val = || rnd.next().unwrap();
    let mut v = rs[val() % 6].clone();
    let n = v.len();
    match val() % 5 {
        0 => (0..val() % 80).map(|_| val() as u8).collect(),
        1 => {
            let mut b = vec![0xc1, (val() % 4) as u8];
            b.extend((0..val() % 60).map(|_| val() as u8));
            b
        }
        2 => v[..val() % (n + 1)].to_vec(),
        3 => {
            let at = val() % n;
            v[at] = val() as u8;
            v
        }
        _ => {
            let i = val() % n;
            v.splice(i..i, (0..4).map(|_| val() as u8));
            v
        }
    }
}
pub(super) fn run(t: &mut Checks) {
    let reqs = [
        open("/home/u/a.txt", None, false),
        open("/home/u/漢字 file.md", Some(120), true),
        open("/", Some(0), false),
        open(&format!("/{}", "x".repeat(4095)), Some(2147483647), true),
        text("stdin", "hello\nworld\n".into(), false),
        text("", String::new(), true),
        text("標準入力", "line ✓\n".repeat(5000), true),
    ];
    let frames = reqs.each_ref().map(|r| r.encode().unwrap());
    let responses = [
        (OK, ""),
        (CLOSED, ""),
        (ERROR, "no such file"),
        (ERROR, ""),
        (ERROR, "エラー"),
    ];
    t.ok(
        7700,
        frames
            .iter()
            .zip(&reqs)
            .all(|(f, r)| Request::decode(f).as_ref() == Ok(r)),
    );
    t.ok(
        7701,
        responses.iter().all(|&(tag, msg)| {
            let decoded = check_response(&control::response(tag, msg), tag);
            if tag == ERROR {
                decoded.as_ref().err().map(String::as_str) == Some(msg)
            } else {
                decoded.is_ok()
            }
        }),
    );
    t.eq(7702, control::MAX_FRAME, 16 * 1024 * 1024 + 8192);
    t.ok(
        7703,
        frames
            .iter()
            .all(|f| frame_len(&f[..control::HEADER]) == Ok(f.len())),
    );
    t.ok(
        7704,
        frames
            .iter()
            .all(|f| check_response(f, OK).is_err() && check_response(f, CLOSED).is_err())
            && responses
                .iter()
                .all(|&(tag, s)| Request::decode(&control::response(tag, s)).is_err()),
    );
    for (i, path) in ["a.txt", "", "/a\0b", &format!("/{}", "x".repeat(4096))]
        .into_iter()
        .enumerate()
    {
        t.ok(
            7705 + i,
            open(path, None, false)
                .encode()
                .and_then(|b| Request::decode(&b))
                .is_err(),
        );
    }
    // The Rust writer already refuses oversize requests. Construct the
    // original oversized header to check the decoder separately.
    let n = 16 * 1024 * 1024 + 9000u32;
    let mut large = vec![0xc1, 2];
    large.extend((n + 10).to_be_bytes());
    large.extend([0, 0, 0, 1, b't']);
    large.extend(n.to_be_bytes());
    large.resize(n as usize + 15, b'a');
    large.push(0);
    t.ok(
        7709,
        frame_len(&large[..6]).is_err() && Request::decode(&large).is_err(),
    );
    drop(large);
    let exact = text("t", "a".repeat(16 * 1024 * 1024), true);
    t.ok(
        7710,
        exact.encode().and_then(|b| Request::decode(&b)).as_ref() == Ok(&exact),
    );
    drop(exact);
    let good = open("/a/b", Some(7), true).encode().unwrap();
    for (i, (offset, value)) in [(11, 255), (0, 194), (1, 9), (good.len() - 1, 2)]
        .into_iter()
        .enumerate()
    {
        let mut bad = good.clone();
        bad[offset] = value;
        t.ok(7711 + i, Request::decode(&bad).is_err());
    }
    t.ok(7715, Request::decode(&[&good[..], b"x"].concat()).is_err());
    t.ok(
        7716,
        frames[..6].iter().all(|f| {
            (0..64.min(f.len()))
                .chain([f.len() - 1])
                .all(|n| Request::decode(&f[..n]).is_err())
        }),
    );
    t.ok(
        7717,
        Request::decode(&[]).is_err() && check_response(&[], OK).is_err(),
    );
    let mut safe = true;
    let mut valid = true;
    let mut rejected = 0;
    for seed in std::iter::successors(Some(0x9e3779b97f4a7c15), |&x| Some(next(x))).take(4000) {
        let bytes = frame(seed, &frames);
        match std::panic::catch_unwind(|| {
            let req = Request::decode(&bytes);
            let _ = std::hint::black_box(check_response(&bytes, OK));
            req
        }) {
            Ok(Ok(r)) => {
                valid &= match r.content {
                    Content::Open(p, _) => p.to_str().is_some_and(|s| {
                        s.starts_with('/') && s.len() <= 4096 && !s.contains('\0')
                    }),
                    Content::Text(n, _) => n.chars().count() <= 4096,
                }
            }
            Ok(Err(_)) => rejected += 1,
            Err(_) => {
                safe = false;
                valid = false;
            }
        }
    }
    t.ok(7718, safe);
    t.ok(7719, valid);
    t.ok(7720, rejected > 2500);
}
