//! Predict the characters needed from a large substitute font. The ordinary
//! page pass remains authoritative. In particular, patterns and Type 3
//! programs can contain text not visited by the extraction pass.
use super::*;
use std::cell::OnceCell;

pub(super) const INCOMPLETE: &str = "Incomplete PDF font subset";

impl Pdf {
    fn page_letters(&self, page: usize, stop: &dyn Fn() -> bool) -> Option<Arc<[char]>> {
        let mut e = Engine::new(self, &|_, _, _| None, stop);
        e.extracting = true;
        e.collecting = Some(Default::default());
        // This additional pass is lazy and bounded independently of drawing.
        e.streams = 16 * 1024 * 1024;
        e.tokens = 1_000_000;
        let result = self.paint_page(page, &mut e, stop, true).ok()?;
        if !result.warnings.is_empty() || stop() {
            return None;
        }
        Some(e.collecting?.into_iter().collect())
    }

    pub(crate) fn display(
        &self,
        page: usize,
        fonts: &font::TextResolver<'_>,
        stop: &dyn Fn() -> bool,
        preview: Option<bool>,
    ) -> Result<Scene> {
        let letters = OnceCell::new();
        let draw = |provider: &font::Resolver<'_>| match preview {
            None => self.render(page, provider, stop),
            Some(thumb) => self.preview(page, provider, stop, thumb),
        };
        let lookup = |name: &str, bold, italic| {
            fonts(name, bold, italic, &|| {
                letters
                    .get_or_init(|| self.page_letters(page, stop))
                    .clone()
            })
        };
        match draw(&lookup) {
            // Drop the entire incomplete scene before retrying exactly once.
            Err(INCOMPLETE) if !stop() => {
                draw(&|name, bold, italic| fonts(name, bold, italic, &|| None))
            }
            result => result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(text: &str) -> Pdf {
        Pdf::open(format!("%PDF-1.5
1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj
2 0 obj <</Type/Pages/MediaBox [0 0 200 100]/Kids[3 0 R]>> endobj
3 0 obj <</Type/Page/Parent 2 0 R/Contents 4 0 R/Resources <</XObject <</X 5 0 R>>>> >> endobj
4 0 obj <<>> stream
/X Do /X Do
endstream
endobj
5 0 obj <</Type/XObject/Subtype/Form/BBox[0 0 200 100]/Resources <</Font <</F 6 0 R>>>> >> stream
BT /F 22 Tf 10 10 Td {text} ET
endstream
endobj
6 0 obj <</Type/Font/Subtype/Type0/BaseFont/Example/Encoding/Identity-H/DescendantFonts[7 0 R]/ToUnicode 8 0 R>> endobj
7 0 obj <</Type/Font/Subtype/CIDFontType0/BaseFont/Example/DW 1000>> endobj
8 0 obj <<>> stream
1 begincodespacerange
<0000> <FFFF>
endcodespacerange
2 beginbfchar
<0001> <65E5>
<0002> <672C>
endbfchar
1 beginbfrange
<3000> <4FFF> <4E00>
endbfrange
endstream
endobj
").into_bytes()).unwrap()
    }
    #[test]
    fn prediction_follows_form_resources_unicode_and_cancellation() {
        let doc = sample("[<0002> 50 <00010001>] TJ");
        assert_eq!(
            doc.page_letters(0, &|| false).as_deref(),
            Some(['日', '本'].as_slice())
        );
        assert!(doc.page_letters(0, &|| true).is_none());
        assert!(doc.page_letters(1, &|| false).is_none());
    }

    #[test]
    fn too_many_different_characters_request_the_whole_face() {
        use std::fmt::Write;
        let mut input = String::from("<");
        for i in 0..=font::MAX_LABEL_CHARS {
            write!(&mut input, "{:04x}", i + 0x3000).unwrap();
        }
        input.push_str("> Tj");
        let doc = sample(&input);
        assert!(doc.page_letters(0, &|| false).is_none());
    }
}
