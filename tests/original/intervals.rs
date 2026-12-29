//! PdfRenderSpec's width painter, including negative and reversed ranges.
//! Move the signed test domain by 40 because PDF character codes are u32.
use super::{Intervals, Map};
use crate::original::Checks;
use std::collections::BTreeMap;
pub(crate) fn run(t: &mut Checks) {
    let mut painted = Intervals::default();
    let mut expanded = BTreeMap::new();
    for k in 1..=400i32 {
        let r = (k * 7919 + 13) % 1009;
        let lo = r % 200 - 20;
        let hi = lo + (r * 31) % 37 - 3;
        painted.insert((lo + 40) as u32, (hi + 40) as u32, k);
        for i in lo..=hi {
            expanded.insert(i, k);
        }
    }
    t.ok(
        5301,
        (-40..=260).all(|i| painted.get((i + 40) as u32) == expanded.get(&i)),
    );
    t.eq(
        5302,
        painted
            .0
            .iter()
            .map(|(lo, (hi, _))| (hi - lo + 1) as usize)
            .sum::<usize>(),
        expanded.len(),
    );
    let mut wide = Intervals::default();
    wide.insert(0, 4_000_000_000, 1);
    t.eq(5303, wide.len(), 1);
    let cm=Map::read(b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n2 begincodespacerange <00> <7F> <8140> <9FFC> endcodespacerange\n2 begincidrange <20> <7E> 1 <8140> <817E> 633 endcidrange\n1 begincidchar <8150> 9999 endcidchar endcmap end end");
    let mut data = &[0x41, 0x81, 0x41, 0x81, 0x50][..];
    let mut codes = vec![];
    while !data.is_empty() {
        let (key, n) = cm.take(data);
        codes.push((key, n));
        assert!(n > 0);
        data = &data[n..];
    }
    t.eq(5357, &codes, &[(0x41, 1), (0x8141, 2), (0x8150, 2)]);
    t.eq(
        5358,
        codes.iter().map(|v| cm.cid(v.0)).collect::<Vec<_>>(),
        [34, 634, 9999],
    );
    t.eq(5359, cm.cid(0x9000), 0);
}
