//! Common, bounded family-name matching for document runs and host fonts.
/// Keep quoted family names intact. Returning slices lets resolvers that
/// accept a whole CSS list distinguish a quoted name from a generic family.
/// A literal apostrophe in a name such as O'Connor is not an opening quote.
pub(crate) fn names(s: &str) -> impl Iterator<Item = &str> {
    let mut quote = None;
    let mut start = true;
    let mut escaped = false;
    s.split(move |c: char| {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
            start = false;
        } else if let Some(q) = quote {
            if c == q {
                quote = None;
            }
        } else if c == ',' {
            start = true;
            return true;
        } else if !c.is_ascii_whitespace() {
            if start && matches!(c, '\'' | '"') {
                quote = Some(c);
            }
            start = false;
        }
        false
    })
    .map(str::trim)
}

pub(crate) fn normalize(name: &str) -> String {
    name.chars()
        .take(128)
        .map(|c| match c {
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap(),
            _ => c,
        })
        .filter(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The caller tries a literal match first. Keep the same style and region
/// together so a serif request never picks a bold sans face ahead of a
/// regular serif. Only fixed font stems are passed to the filesystem index.
pub(crate) fn cjk(f: &str) -> Option<&'static [&'static str]> {
    Some(match f {
        "msgothic" | "mspgothic" | "msuigothic" | "meiryo" | "meiryoui" | "yugothic"
        | "yugothicui" | "ipagothic" | "ipapgothic" | "ipaexgothic" | "msゴシック"
        | "mspゴシック" | "游ゴシック" | "メイリオ" | "notosansjp" | "notosanscjkjp"
        | "sourcehansansjp" => &[
            "notosanscjk",
            "sourcehansans",
            "yugothr",
            "meiryo",
            "msgothic",
            "ipag",
            "droidsansfallbackfull",
        ],
        "msmincho" | "mspmincho" | "yumincho" | "ipamincho" | "ipapmincho" | "ipaexmincho"
        | "ms明朝" | "msp明朝" | "游明朝" | "notoserifjp" | "notoserifcjkjp"
        | "sourcehanserifjp" => &[
            "notoserifcjk",
            "sourcehanserif",
            "yumin",
            "msmincho",
            "ipam",
            "hanamina",
        ],
        "msyh" | "microsoftyahei" | "microsoftyaheiui" | "simhei" | "notosanssc"
        | "notosanscjk" | "notosanscjksc" | "sourcehansans" | "sourcehansanssc" | "黑体"
        | "微软雅黑" | "等线" | "华文黑体" => &[
            "notosanscjk",
            "sourcehansans",
            "msyh",
            "deng",
            "simhei",
            "wqyzenhei",
            "droidsansfallbackfull",
            "msgothic",
        ],
        "simsun" | "nsimsun" | "simsunextb" | "kaiti" | "fangsong" | "stsong" | "notoserifsc"
        | "notoserifcjk" | "notoserifcjksc" | "sourcehanserif" | "sourcehanserifsc" | "宋体"
        | "新宋体" | "楷体" | "仿宋" | "华文宋体" => &[
            "notoserifcjk",
            "sourcehanserif",
            "simsun",
            "nsimsun",
            "songti",
            "uming",
            "hanamina",
        ],
        "msjh" | "microsoftjhenghei" | "notosanstc" | "notosanshk" | "notosanscjktc"
        | "notosanscjkhk" | "sourcehansanstc" | "微軟正黑體" => &[
            "notosanscjk",
            "sourcehansans",
            "msjh",
            "pingfang",
            "droidsansfallbackfull",
        ],
        "mingliu" | "pmingliu" | "dfkaisb" | "notoseriftc" | "notoserifhk" | "notoserifcjktc"
        | "notoserifcjkhk" | "sourcehanseriftc" | "新細明體" | "細明體" | "標楷體" => &[
            "notoserifcjk",
            "sourcehanserif",
            "mingliu",
            "pmingliu",
            "songti",
            "uming",
            "hanamina",
        ],
        "malgungothic" | "gulim" | "gulimche" | "dotum" | "dotumche" | "undotum" | "notosanskr"
        | "notosanscjkkr" | "sourcehansanskr" | "맑은고딕" | "굴림" | "굴림체" | "돋움"
        | "돋움체" => &[
            "notosanscjk",
            "sourcehansans",
            "malgun",
            "gulim",
            "nanumgothic",
            "undotum",
            "droidsansfallbackfull",
        ],
        "batang" | "batangche" | "gungsuh" | "gungsuhche" | "unbatang" | "notoserifkr"
        | "notoserifcjkkr" | "sourcehanserifkr" | "바탕" | "바탕체" | "궁서" | "궁서체" => {
            &[
                "notoserifcjk",
                "sourcehanserif",
                "batang",
                "nanummyeongjo",
                "unbatang",
                "hanamina",
            ]
        }
        _ => return None,
    })
}
