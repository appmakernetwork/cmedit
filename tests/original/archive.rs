//! Spec.hs ZIP local headers, central directory and XML pull stream.
//! The reference ZIP fixtures deliberately put zero in each CRC field.
//! The office reader fixtures use actual checksums so parsing is reachable.
use super::{Archive, magic, member_text};
use crate::{
    formats::{
        inflate::crc32,
        xml::{self, Event},
    },
    original::Checks,
};
use std::io::Cursor;

struct Member<'a> {
    name: &'a [u8],
    raw: &'a [u8],
    size: u32,
    flags: u16,
    method: u16,
    extra: &'a [u8],
    crc: u32,
}
fn stored<'a>(name: &'a str, data: &'a [u8]) -> Member<'a> {
    Member {
        name: name.as_bytes(),
        raw: data,
        size: data.len() as u32,
        flags: 0x800,
        method: 0,
        extra: b"",
        crc: 0,
    }
}
fn put(out: &mut Vec<u8>, n: u32) {
    out.extend(n.to_le_bytes())
}
fn shorts(out: &mut Vec<u8>, ns: &[u16]) {
    for n in ns {
        out.extend(n.to_le_bytes())
    }
}
fn archive(items: &[Member<'_>], comment: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    let mut cd = vec![];
    for m in items {
        let offset = out.len() as u32;
        let n = m.raw.len() as u32;
        let len = m.name.len() as u16;
        put(&mut out, 0x04034b50);
        shorts(&mut out, &[20, m.flags, m.method, 0, 0]);
        for k in [m.crc, n, n] {
            put(&mut out, k)
        }
        shorts(&mut out, &[len, m.extra.len() as u16]);
        out.extend(m.name);
        out.extend(m.extra);
        out.extend(m.raw);
        put(&mut cd, 0x02014b50);
        shorts(&mut cd, &[20, 20, m.flags, m.method, 0, 0]);
        for k in [m.crc, n, m.size] {
            put(&mut cd, k)
        }
        shorts(&mut cd, &[len, 0, 0, 0, 0]);
        put(&mut cd, 0);
        put(&mut cd, offset);
        cd.extend(m.name);
    }
    let offset = out.len() as u32;
    let count = items.len() as u16;
    out.extend_from_slice(&cd);
    put(&mut out, 0x06054b50);
    shorts(&mut out, &[0, 0, count, count]);
    put(&mut out, cd.len() as u32);
    put(&mut out, offset);
    shorts(&mut out, &[comment.len() as u16]);
    out.extend(comment);
    out
}
pub(crate) fn zero_crc(files: &[(&str, &str)]) -> Vec<u8> {
    let list = files
        .iter()
        .map(|(name, data)| stored(name, data.as_bytes()))
        .collect::<Vec<_>>();
    archive(&list, b"")
}
pub(crate) fn package(files: &[(&str, &str)]) -> Vec<u8> {
    package_bytes(
        &files
            .iter()
            .map(|(name, data)| (*name, data.as_bytes()))
            .collect::<Vec<_>>(),
    )
}
pub(crate) fn package_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
    let list = files
        .iter()
        .map(|(name, data)| Member {
            crc: crc32(data),
            ..stored(name, data)
        })
        .collect::<Vec<_>>();
    archive(&list, b"")
}
fn open(data: &[u8]) -> Archive<Cursor<&[u8]>> {
    Archive::open(Cursor::new(data)).unwrap().for_view()
}
#[test]
fn read_only_recovery_never_ignores_supplied_checksums_or_sizes() {
    let raw = zero_crc(&[("a", "unverified")]);
    let mut view = open(&raw);
    assert_eq!(view.member("a").unwrap(), b"unverified");
    assert!(view.unverified());
    let mut strict = Archive::open(Cursor::new(&raw)).unwrap();
    assert!(strict.member("a").is_err());
    let mixed = archive(
        &[
            stored("a", b"data"),
            Member {
                crc: crc32(b"x"),
                ..stored("b", b"x")
            },
        ],
        b"",
    );
    assert!(open(&mixed).member("a").is_err());
    let mut partial = raw.clone();
    partial[14] = 5;
    assert!(open(&partial).member("a").is_err());
    let corrupt = archive(
        &[Member {
            crc: crc32(b"good"),
            ..stored("a", b"evil")
        }],
        b"",
    );
    assert!(open(&corrupt).member("a").is_err());
    let wrong = archive(
        &[Member {
            size: 5,
            ..stored("a", b"evil")
        }],
        b"",
    );
    assert!(open(&wrong).member("a").is_err());
}
fn listing(t: &mut Checks) {
    let a = archive(
        &[
            stored("README.md", b"hello"),
            stored("src/", b""),
            stored("src/main.c", b"int main(void){}"),
            stored("src/util/str.h", b"x"),
            Member {
                flags: 0x801,
                ..stored("secret.txt", &[0; 4])
            },
        ],
        b"an archive comment",
    );
    t.ok(972, magic(&a));
    t.ok(973, !magic(b"PKZIP is not a zip"));
    t.ok(974, !magic(&a[..3]));
    let dir = open(&a);
    let es = &dir.entries;
    t.eq(975, es.len(), 5);
    t.eq(976, dir.comment.as_str(), "an archive comment");
    t.eq(
        977,
        es.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        [
            "README.md",
            "src/",
            "src/main.c",
            "src/util/str.h",
            "secret.txt",
        ],
    );
    t.eq(978, es[0].size, 5);
    t.ok(979, es[1].directory);
    t.ok(980, !es[0].directory);
    t.ok(981, es[4].encrypted);
    t.ok(982, !es[..4].iter().any(|v| v.encrypted));
    let s = dir.listing_named("demo.zip", &|| false).unwrap();
    for (id, v) in [
        (983, "demo.zip"),
        (984, "4 files in 2 folders"),
        (985, "an archive comment"),
        (986, "encrypted"),
        (988, "src/"),
        (989, "util/"),
    ] {
        t.ok(id, s.contains(v));
    }
    t.ok(987, s.contains("├── ") && s.contains("└── "));
    t.ok(
        990,
        ["README.md", "main.c", "str.h", "secret.txt"]
            .iter()
            .all(|f| s.contains(f)),
    );
    t.ok(991, !s.contains("PK"));
    let mut stub = vec![b'X'; 5000];
    stub.extend(&a);
    t.eq(992, open(&stub).entries.len(), 5);
    let bytes = archive(&[], b"");
    let empty = open(&bytes);
    t.eq(993, empty.entries.len(), 0);
    t.ok(
        994,
        empty
            .listing_named("e.zip", &|| false)
            .unwrap()
            .contains("empty"),
    );
    let bytes = archive(
        &[Member {
            flags: 0,
            name: b"caf\x82",
            ..stored("", b"")
        }],
        b"",
    );
    t.eq(995, open(&bytes).entries[0].name.as_str(), "café");
    for (i, input) in [&a[..40], &a[40..], b"", b"PK\x03\x04", &[b'A'; 200]]
        .into_iter()
        .enumerate()
    {
        t.ok(
            996 + i,
            std::panic::catch_unwind(|| Archive::open(Cursor::new(input))).is_ok(),
        )
    }
}
fn members(t: &mut Checks) {
    let plain = b"hello deflate world, hello deflate world, hello deflate world";
    let compressed = &[
        203, 72, 205, 201, 201, 87, 72, 73, 77, 203, 73, 44, 73, 85, 40, 207, 47, 202, 73, 209, 81,
        200, 32, 82, 16, 0,
    ];
    let mut items = [
        stored("a.txt", b"first member"),
        Member {
            method: 8,
            size: plain.len() as u32,
            extra: b"EXTRA-LOCAL",
            ..stored("b.txt", compressed)
        },
        Member {
            flags: 0x801,
            ..stored("enc.txt", &[0; 4])
        },
        Member {
            method: 14,
            ..stored("lzma.txt", b"xxxx")
        },
    ];
    let arc = archive(&items, b"");
    let mut strict = Archive::open(Cursor::new(&arc)).unwrap();
    assert!(strict.member("a.txt").is_err());
    let mut a = open(&arc);
    t.ok(1030, !a.entries.is_empty());
    t.ok(
        1031,
        a.entries.windows(2).all(|p| p[0].offset < p[1].offset),
    );
    t.eq(1032, a.member("a.txt"), Ok(b"first member".to_vec()));
    t.eq(1033, a.member("b.txt"), Ok(plain.to_vec()));
    assert!(a.unverified());
    t.ok(
        1034,
        a.member("enc.txt")
            .is_err_and(|s| s.to_ascii_lowercase().contains("encrypted")),
    );
    t.ok(
        1035,
        a.member("lzma.txt")
            .is_err_and(|s| s.to_ascii_lowercase().contains("lzma")),
    );
    t.eq(
        1036,
        a.index.get("b.txt").map(|i| a.entries[*i].name.as_str()),
        Some("b.txt"),
    );
    t.ok(1037, !a.has("nope"));
    let mut stub = vec![0x5a; 777];
    stub.extend(&arc);
    t.eq(
        1038,
        open(&stub).member("a.txt"),
        Ok(b"first member".to_vec()),
    );
    // The same two payloads with correct checksums must be readable.
    items[0].crc = crc32(b"first member");
    items[1].crc = crc32(plain);
    let valid = archive(&items, b"");
    let mut a = open(&valid);
    assert_eq!(a.member("a.txt").unwrap(), b"first member");
    assert_eq!(a.member("b.txt").unwrap(), plain);
    let mut valid_stub = vec![0x5a; 777];
    valid_stub.extend(&valid);
    assert_eq!(open(&valid_stub).member("a.txt").unwrap(), b"first member");
    for (id, bytes) in [(1039, vec![b'A'; 30]), (1040, vec![b'P'; 10])] {
        let mut a = open(&valid);
        a.input = Cursor::new(bytes.as_slice());
        t.ok(id, a.member("a.txt").is_err())
    }
    assert_eq!(open(&package(&[("a", "hi")])).text("a"), Ok("hi".into()));
}
fn xml(t: &mut Checks) {
    let events = |s: &str| {
        xml::parse(s)
            .map(|e| match e {
                Event::Start(tag) => format!(
                    "+{}{}",
                    tag.name,
                    tag.attributes()
                        .map(|(k, v)| format!(" {k}={v}"))
                        .collect::<String>()
                ),
                Event::End(tag) => format!("-{tag}"),
                Event::Text(text) => text.into_owned(),
            })
            .collect::<Vec<_>>()
    };
    let names = |s: &str| {
        xml::parse(s)
            .filter_map(|ev| {
                if let Event::Start(tag) = ev {
                    Some(tag.name.to_string())
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
    };
    let text = |s: &str| {
        xml::parse(s)
            .filter_map(|ev| {
                if let Event::Text(t) = ev {
                    Some(t.into_owned())
                } else {
                    None
                }
            })
            .collect::<String>()
    };
    t.eq(
        1001,
        events("<a><b>hi</b></a>"),
        ["+a", "+b", "hi", "-b", "-a"],
    );
    t.eq(1002, events("<br/>"), ["+br", "-br"]);
    t.eq(1003, names("<w:p><w:r/></w:p>"), ["p", "r"]);
    t.eq(1004, events(r#"<c r="A1" t="s"/>"#), ["+c r=A1 t=s", "-c"]);
    for (i, (s, w)) in [
        ("<a b='x y'/>", "+a b=x y"),
        ("<a b=x/>", "+a b=x"),
        ("<a hidden/>", "+a hidden="),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(1005 + i, events(s), [w, "-a"])
    }
    for (i, (s, w)) in [
        ("<a>&amp;&lt;&gt;&quot;&apos;</a>", "&<>\"'"),
        ("<a>&#65;&#x42;&#8212;</a>", "AB—"),
        ("<a>&nbsp;&mdash;&rsquo;</a>", "\u{a0}—’"),
        ("<a>a&foo;b</a>", "a&foo;b"),
        ("<a>plain text</a>", "plain text"),
        ("<a><![CDATA[x < y & z]]></a>", "x < y & z"),
        ("<a>x<!-- <b>no</b> -->y</a>", "xy"),
        ("<?xml version=\"1.0\"?><a>x</a>", "x"),
        ("<!DOCTYPE a [<!ENTITY x \"y\">]><a>hi</a>", "hi"),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(1008 + i, text(s), w)
    }
    t.eq(1017, names("<a><b>text"), ["a", "b"]);
    t.eq(1018, names("</b><a/>"), ["a"]);
    t.eq(1019, text("<a>3 < 4</a>"), "3 < 4");
    t.ok(
        1020,
        std::panic::catch_unwind(|| events("<a b=\"c")).is_ok(),
    );
    t.eq(1021, events("<a><!-- x"), ["+a"]);
    t.ok(
        1022,
        xml::parse(&("<x>".repeat(306) + "deep")).count() <= 257,
    );
    t.eq(
        1025,
        member_text(vec![0xef, 0xbb, 0xbf, b'h', b'i']),
        Ok("hi".into()),
    );
    t.eq(
        1026,
        member_text(vec![0xff, 0xfe, b'h', 0, b'i', 0]),
        Ok("hi".into()),
    );
    for (id, v, w) in [
        (1027, "1440", Some(1440)),
        (1028, "-360", Some(-360)),
        (1029, "auto", None),
    ] {
        let src = format!("<a n='{v}'/>");
        let n = xml::parse(&src).find_map(|ev| {
            if let Event::Start(tag) = ev {
                tag.attr("n")?.parse::<i32>().ok()
            } else {
                None
            }
        });
        t.eq(id, n, w)
    }
}
pub(crate) fn run(t: &mut Checks) {
    listing(t);
    members(t);
    xml(t);
}
