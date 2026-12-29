//! SvgSpec's selector and declaration checks.
use super::{comments, decls, parse_selector, sheet};
use crate::original::Checks;
pub(in crate::formats::svg) fn run(t: &mut Checks) {
    let spec = |s: &str| {
        parse_selector(s).map(|s| (s.priority >> 16, s.priority >> 8 & 255, s.priority & 255))
    };
    t.eq(4603, spec("#a .b c"), Some((1, 1, 1)));
    t.eq(4604, spec("rect[x]:first-child"), Some((0, 2, 1)));
    t.eq(4605, spec("*"), Some((0, 0, 0)));
    t.eq(4606, ["a ! b", "."].map(spec), [None; 2]);
    t.eq(
        4607,
        decls("fill: red !important; stroke:url(data:a;b) ; ; bad")
            .into_iter()
            .map(|d| (d.key, d.value, d.important))
            .collect::<Vec<_>>(),
        [("fill", "red", true), ("stroke", "url(data:a;b)", false)],
    );
    // A selector list shares its declarations in Rust.
    let count = |s: &str| {
        sheet(&comments(s))
            .iter()
            .map(|r| r.selectors.len())
            .sum::<usize>()
    };
    t.eq(
        4608,
        count(
            "/* x */ @import url(a.css); @media screen { rect { fill: red } } rect { fill: blue }",
        ),
        1,
    );
    t.eq(4609, count("a, b, c { fill: red }"), 3);
    t.eq(4610, count("a, b!c { fill: red }"), 0);
}
