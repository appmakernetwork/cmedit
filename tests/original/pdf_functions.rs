//! PdfImageSpec functions. Work in the implementation's component type,
//! retaining the reference tolerances even for interpolation with f32.
use super::{Function, Kind, Pdf, Value};
use crate::{
    formats::pdf::{
        original_pdf::stream,
        original_pdf_objects::{doc, value},
    },
    original::Checks,
};

fn read(f: &Pdf, spec: &Value) -> Option<Function> {
    let mut budget = super::super::MAX_STREAM;
    Function::read(f, spec, &mut budget)
}
fn ps(code: impl AsRef<[u8]>, dom: &str, range: &str) -> Option<Function> {
    let dict = format!("/FunctionType 4 /Domain {dom} /Range {range}");
    let pdf = Pdf::open(doc("", vec![(10, stream(&dict, code))])).ok()?;
    read(&pdf, &Value::Ref(10))
}
fn test(func: Option<Function>, samples: &[(&[f32], &[f32])], tol: f32) -> bool {
    func.is_some_and(|f| {
        samples.iter().all(|(args, expected)| {
            let actual = f.eval(args);
            expected
                .iter()
                .zip(actual)
                .all(|(a, b)| (a - b).abs() <= tol)
        })
    })
}
pub(crate) fn run(t: &mut Checks) {
    let objects=vec![
        (10,b"<< /FunctionType 2 /Domain [0 1] /C0 [0 0.5] /C1 [1 1] /N 2 >>".to_vec()),
        (11,b"<< /FunctionType 2 /Domain [0 1] /C0 [1] /C1 [0] /N 1 >>".to_vec()),
        (12,b"<< /FunctionType 3 /Domain [0 1] /Functions [11 0 R 11 0 R] /Bounds [0.5] /Encode [0 1 1 0] >>".to_vec()),
        (13,stream("/FunctionType 0 /Domain [0 1] /Range [0 1 0 1] /Size [3] /BitsPerSample 8",[0,255,128,0,255,128])),
        (14,stream("/FunctionType 0 /Domain [0 1 0 1] /Range [0 1] /Size [2 2] /BitsPerSample 8",[0,255,255,0])),
        (15,stream("/FunctionType 0 /Domain [0 1] /Range [0 1] /Size [2] /BitsPerSample 4 /Decode [1 0]",[15])),
        (16,stream("/FunctionType 0 /Domain [0 1] /Range [0 1] /Size [2] /BitsPerSample 12 /Encode [1 0]",[0,15,255])),
        (17,b"<< /FunctionType 3 /Domain [0 1] /Functions [17 0 R] /Bounds [] /Encode [0 1] >>".to_vec()),
        (18,stream("/FunctionType 0 /Domain [0 1] /Range [0 1] /Size [2] /BitsPerSample 32",[0,0,0,0,255,255,255,255])),
    ];
    let pdf = Pdf::open(doc("", objects)).unwrap();
    let get = |id| read(&pdf, &Value::Ref(id));
    t.ok(4443, test(get(10), &[(&[0.5], &[0.25, 0.625])], 1e-9));
    t.ok(4444, test(get(10), &[(&[3.], &[1., 1.])], 1e-9));
    let stitch = get(12).map(|f| [0.25, 0.75, 0.6].map(|x| f.eval(&[x])[0]));
    t.eq(4445, stitch, Some([0.5, 0.5, 0.2]));
    t.ok(
        4446,
        test(get(13), &[(&[0.25], &[64. / 255., 127.5 / 255.])], 1e-6),
    );
    t.ok(4447, test(get(13), &[(&[1.], &[1., 128. / 255.])], 1e-9));
    t.ok(
        4448,
        test(
            get(14),
            &[(&[0.5, 0.5], &[0.5]), (&[0.25, 0.], &[0.25])],
            1e-6,
        ),
    );
    for (case, id) in [(4449, 15), (4450, 16)] {
        t.ok(case, test(get(id), &[(&[0.], &[1.]), (&[1.], &[0.])], 1e-9));
    }
    t.ok(
        4451,
        test(get(18), &[(&[1.], &[1.]), (&[0.5], &[0.5])], 1e-9),
    );
    t.ok(4452, get(17).is_none());
    let actual = read(&pdf, &value("[11 0 R 10 0 R]")).map(|f| {
        let count = match &f.kind {
            Kind::Channels(parts) => parts.len(),
            _ => 0,
        };
        (count, f.eval(&[0.5])[..3].to_vec())
    });
    t.eq(4453, actual, Some((3, vec![0.5, 0.25, 0.625])));
    let one = "[0 1]";
    let two = "[0 1 0 1]";
    let stack = format!("{{ {} }}", vec!["1"; 150].join(" "));
    let calc = |code: &str, domain: &str, range: &str, samples: &[(&[f32], &[f32])]| {
        test(ps(code, domain, range), samples, 1e-9)
    };
    t.ok(
        4454,
        calc(
            "{ 2 copy add 3 1 roll mul }",
            two,
            "[0 2 0 1]",
            &[(&[0.5, 0.25], &[0.75, 0.125])],
        ),
    );
    t.ok(
        4455,
        calc(
            "{ dup 0.5 gt { 1 } { 0 } ifelse }",
            one,
            two,
            &[(&[0.7], &[0.7, 1.]), (&[0.2], &[0.2, 0.])],
        ),
    );
    t.ok(
        4456,
        calc("{ dup 0.5 lt { pop 0 } if }", one, one, &[(&[0.3], &[0.])]),
    );
    t.ok(
        4457,
        calc(
            "{ cvi 3 idiv 7 mod }",
            "[0 100]",
            "[0 100]",
            &[(&[50.], &[2.])],
        ),
    );
    t.ok(
        4458,
        calc(
            "{ cvi 2 bitshift }",
            "[0 10]",
            "[0 100]",
            &[(&[3.], &[12.])],
        ),
    );
    t.ok(
        4459,
        calc(
            "{ 1 2 3 3 1 roll }",
            "[0 10]",
            "[0 10 0 10 0 10 0 10]",
            &[(&[5.], &[5., 3., 1., 2.])],
        ),
    );
    t.ok(
        4460,
        calc(
            "{ 0 index add 1 copy pop }",
            one,
            "[0 2]",
            &[(&[0.3], &[0.6])],
        ),
    );
    t.ok(
        4461,
        calc(
            "{ pop 90 sin 1 1 atan }",
            one,
            "[0 1 0 360]",
            &[(&[0.], &[1., 45.])],
        ),
    );
    t.ok(
        4462,
        calc(
            "{ 0.5 ge true and { 1 } { 0 } ifelse }",
            one,
            one,
            &[(&[0.5], &[1.])],
        ),
    );
    t.ok(
        4463,
        calc("{ 0 div }", one, "[0.25 1]", &[(&[0.5], &[0.25])]),
    );
    t.ok(4464, calc(&stack, one, one, &[(&[0.5], &[0.])]));
    t.ok(4465, calc("{ 10 mul }", one, one, &[(&[0.5], &[1.])]));
    t.ok(4466, ps("{ 1 frobnicate }", one, one).is_none());
    t.ok(
        4467,
        calc(
            "{ pop 2.5e-1 16#10 add }",
            one,
            "[0 100]",
            &[(&[0.], &[16.25])],
        ),
    );
    let no_nan =
        |f: Option<Function>, x| f.is_some_and(|g| g.eval(&[x]).iter().all(|v| !v.is_nan()));
    t.eq(
        4468,
        [
            no_nan(ps("{ -1 exp }", "[-1 1]", one), 0.),
            no_nan(get(10), f32::NAN),
        ],
        [true, true],
    );
    let data = b"{ 2 copy add 3 1 roll mul dup 0.5 gt { exch } { 1 index } ifelse }";
    let ok = super::super::original_pdf_objects::mutations(data, |bytes| {
        std::hint::black_box(ps(bytes, two, "[0 1 0 1 0 1]").map(|f| f.eval(&[0.3, 0.7])));
    });
    t.ok(4548, ok);
}
