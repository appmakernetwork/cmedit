{-# LANGUAGE OverloadedStrings #-}
-- | Tests for the OOXML parser of the graphical DOCX page view (plan 0043,
-- workstream A): "Cmedit.Opc", "Cmedit.DocxStyle", "Cmedit.DocxNum",
-- "Cmedit.DocxParse" and the reflow mapping's ordinals in "Cmedit.Docx".
--
-- Unit tests run on hand-built packages. The corpus tests read the
-- synthetic fixtures, the hostile files and the fuzz corpus of workstream H
-- (@~\/.cache\/cmedit-work\/p43\/docx\/@) and are skipped, with a line
-- saying so, when that directory is missing.
--
-- Spec.hs calls 'docxParseSpec' with its own @check@.
module DocxParseSpec (docxParseSpec, loadDocx, modelProblems) where

import Control.Exception (SomeException, evaluate, try)
import Control.Monad (forM, forM_, unless, when)
import Data.Bits (xor)
import qualified Data.ByteString as BS
import Data.Char (isSpace)
import Data.Foldable (toList)
import qualified Data.IntMap.Strict as IM
import qualified Data.IntSet as IS
import Data.List (isSuffixOf, sort)
import qualified Data.Map.Strict as M
import Data.Maybe (isJust, isNothing, mapMaybe)
import qualified Data.Sequence as Seq
import qualified Data.Set as S
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import System.Directory (doesDirectoryExist, getHomeDirectory, listDirectory)
import System.Timeout (timeout)
import Data.Time.Clock (diffUTCTime, getCurrentTime)

import Cmedit.DocModel
import Cmedit.Docx (docxBodyResolve, docxPars, docxParsIndexed)
import Cmedit.DocxParse
import Cmedit.Opc
import Cmedit.Rtf (RtfPar(..), RtfRun(..))
import Cmedit.Scene (Color(..))
import Cmedit.Types (ptrEq)
import Cmedit.XmlNs (RelTarget(..), nsEventsBytes)
import qualified Cmedit.Zip as Z

docxParseSpec :: (String -> Bool -> IO ()) -> IO ()
docxParseSpec check = do
  opcTests check
  partOrderTests check
  styleTests check
  numberingTests check
  runTests check
  tableTests check
  sectionTests check
  fieldTests check
  noteTests check
  objectTests check
  objectBudgetTests check
  ordinalTests check
  miscTests check
  corpusTests check

------------------------------------------------------------------------------
-- Building packages

nsDecl :: T.Text
nsDecl = T.concat
  [ " xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\""
  , " xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\""
  , " xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\""
  , " xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\""
  , " xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\""
  , " xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\""
  , " xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\""
  , " xmlns:wps=\"http://schemas.microsoft.com/office/word/2010/wordprocessingShape\"" ]

rel :: T.Text -> T.Text -> T.Text -> T.Text
rel i ty tg = T.concat [ "<Relationship Id=\"", i, "\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/"
                       , ty, "\" Target=\"", tg, "\"/>" ]

rels :: [T.Text] -> T.Text
rels xs = T.concat ("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">" : xs ++ ["</Relationships>"])

-- A package from (member, content) pairs plus a document body; the body's
-- relationships name styles, numbering, settings, footnotes, endnotes and
-- a theme when those members are given, plus any extra relationships.
mkPkg :: [(T.Text, T.Text)] -> [T.Text] -> T.Text -> Package
mkPkg parts extraRels body =
  let has n = isJust (lookup n parts)
      std = [ rel ("rS" <> k) k tg | (k, tg, m) <- [ ("styles", "styles.xml", "word/styles.xml")
                                                  , ("numbering", "numbering.xml", "word/numbering.xml")
                                                  , ("settings", "settings.xml", "word/settings.xml")
                                                  , ("footnotes", "footnotes.xml", "word/footnotes.xml")
                                                  , ("endnotes", "endnotes.xml", "word/endnotes.xml")
                                                  , ("theme", "theme/theme1.xml", "word/theme/theme1.xml")
                                                  , ("fontTable", "fontTable.xml", "word/fontTable.xml") ]
                                    , has m ]
      doc = T.concat ["<w:document", nsDecl, "><w:body>", body, "</w:body></w:document>"]
      allParts = [ ("_rels/.rels", rels [rel "rId1" "officeDocument" "word/document.xml"])
                 , ("word/document.xml", doc)
                 , ("word/_rels/document.xml.rels", rels (std ++ extraRels)) ] ++ parts
      m = M.fromList [ (k, TE.encodeUtf8 v) | (k, v) <- allParts ]
  in Package (M.keys m ++ ["word/media/image1.png"]) (`M.lookup` m)

doc1 :: T.Text -> DocModel
doc1 = parseDocx . mkPkg [] []

withStyles :: T.Text -> T.Text -> DocModel
withStyles st body = parseDocx (mkPkg [("word/styles.xml", stylesXml st)] [] body)

stylesXml :: T.Text -> T.Text
stylesXml inner = T.concat ["<w:styles", nsDecl, ">", inner, "</w:styles>"]

p :: T.Text -> T.Text
p t = "<w:p><w:r><w:t xml:space=\"preserve\">" <> t <> "</w:t></w:r></w:p>"

pars :: DocModel -> [Par]
pars dm = [ x | BPar x <- toList (dmBlocks dm) ]

parText :: Par -> T.Text
parText x = T.concat (map inlText (toList (parInlines x)))

inlText :: Inline -> T.Text
inlText i = case i of
  IRun _ t -> t
  ITab _ -> "\t"
  IBreak _ _ -> "\n"
  IField _ _ _ c -> c
  _ -> T.empty

runsOf :: Par -> [(RunProps, T.Text)]
runsOf x = [ (rp, t) | IRun rp t <- toList (parInlines x) ]

------------------------------------------------------------------------------
-- OPC

opcTests :: (String -> Bool -> IO ()) -> IO ()
opcTests check = do
  check "opc: a relative target resolves against its part's directory"
    (resolveTarget "word/document.xml" "media/image1.png" == Just "word/media/image1.png"
       && resolveTarget "word/document.xml" "../customXml/item1.xml" == Just "customXml/item1.xml"
       && resolveTarget "word/document.xml" "/word/styles.xml" == Just "word/styles.xml"
       && resolveTarget "word/document.xml" "./a/../b.xml" == Just "word/b.xml"
       && resolveTarget "" "word/document.xml" == Just "word/document.xml")
  check "opc: percent escapes are decoded and fragments dropped"
    (resolveTarget "word/document.xml" "media/a%20b%C3%A9.png" == Just "word/media/a b\233.png"
       && resolveTarget "word/document.xml" "media/x.png#frag" == Just "word/media/x.png")
  check "opc: traversal, schemes, UNC and backslashes are rejected"
    (all (isNothing . resolveTarget "word/document.xml")
       [ "../../etc/passwd", "../../../x", "http://example.com/a.png", "file:///etc/passwd"
       , "\\\\127.0.0.1\\share\\a.png", "//server/share", "C:\\x.png", "media\\a.png", "", "%2e%2e/%2e%2e/x"
       , "media/%5C..%5Cx" ])
  check "opc: relsPartFor"
    (relsPartFor "word/document.xml" == "word/_rels/document.xml.rels"
       && relsPartFor "" == "_rels/.rels" && relsPartFor "word/charts/chart1.xml" == "word/charts/_rels/chart1.xml.rels")
  let idx = memberIndex ["word/Media/Image1.PNG", "word/document.xml", "/word/styles.xml"]
      rs = parseRels (TE.encodeUtf8 (rels
             [ rel "rId1" "image" "media/image1.png"
             , "<Relationship Id=\"rId2\" Type=\"x/image\" Target=\"http://evil/a.png\" TargetMode=\"External\"/>"
             , rel "rId3" "image" "media/missing.png"
             , rel "rId4" "image" "../../../etc/passwd"
             , rel "rId5" "styles" "styles.xml" ]))
      lk = mkRelLookup idx "word/document.xml" rs
  check "opc: lookups are case-insensitive and give the member as written"
    (lk "rId1" == RelPart "word/Media/Image1.PNG" "image" && lk "rId5" == RelPart "/word/styles.xml" "styles")
  check "opc: external targets are never resolved; missing and escaping ones are missing"
    (lk "rId2" == RelExternal "http://evil/a.png" && lk "rId3" == RelMissing && lk "rId4" == RelMissing
       && lk "nope" == RelMissing)
  check "opc: relsOfKind keeps the part's order"
    (relsOfKind idx "word/document.xml" rs "image"
       == [RelPart "word/Media/Image1.PNG" "image", RelExternal "http://evil/a.png", RelMissing, RelMissing])
  check "opc: parseRels is total on garbage"
    (null (parseRels "not xml") && null (parseRels BS.empty))
  let ct = parseContentTypes (TE.encodeUtf8 (T.concat
             [ "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">"
             , "<Default Extension=\"xml\" ContentType=\"application/xml\"/>"
             , "<Override PartName=\"/word/main2.xml\" ContentType=\""
             , head mainDocumentTypes, "\"/></Types>" ]))
  check "opc: content types by override and by extension"
    (contentTypeOf ct "word/main2.xml" == Just (head mainDocumentTypes)
       && contentTypeOf ct "word/other.xml" == Just "application/xml")
  check "opc: the body resolver follows _rels/.rels, then content types, then the path"
    (officeDocumentTarget ["word/doc2.xml", "word/document.xml"]
        (Just (TE.encodeUtf8 (rels [rel "r" "officeDocument" "word/doc2.xml"]))) Nothing == Just "word/doc2.xml"
     && docxBodyResolve ["word/main2.xml", "word/document.xml"] Nothing
          (Just (TE.encodeUtf8 (T.concat [ "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">"
                                        , "<Override PartName=\"/word/main2.xml\" ContentType=\""
                                        , head mainDocumentTypes, "\"/></Types>" ]))) == Just "word/main2.xml"
     && docxBodyResolve ["word/document.xml"] (Just "garbage") Nothing == Just "word/document.xml"
     && docxBodyResolve ["word/document.xml"]
          (Just (TE.encodeUtf8 (rels [rel "r" "officeDocument" "../../evil.xml"]))) Nothing == Just "word/document.xml"
     && docxBodyResolve ["a.txt"] Nothing Nothing == Nothing)
  let guid = "{12345678-9ABC-DEF0-1122-334455667788}"
      font = BS.pack [0 .. 99]
  check "opc: the font key is the GUID's bytes reversed"
    (fontKeyBytes guid == Just [0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 0xF0, 0xDE, 0xBC, 0x9A, 0x78, 0x56, 0x34, 0x12]
       && isNothing (fontKeyBytes "{1234}") && isNothing (fontKeyBytes "{ZZ345678-9ABC-DEF0-1122-334455667788}"))
  check "opc: de-obfuscation XORs exactly the first 32 bytes and is an involution"
    (case deobfuscateFont guid font of
       Just d -> BS.drop 32 d == BS.drop 32 font
                 && BS.index d 0 == (0 `xor` 0x88) && BS.index d 16 == (16 `xor` 0x88) && BS.index d 31 == (31 `xor` 0x12)
                 && deobfuscateFont guid d == Just font
       Nothing -> False)
  check "opc: de-obfuscation of a normal font, against a fixed vector"
    (let key = [0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 0xF0, 0xDE, 0xBC, 0x9A, 0x78, 0x56, 0x34, 0x12]
     in deobfuscateFont guid font == Just (BS.pack (zipWith xor [0 .. 31] (key ++ key)) <> BS.pack [32 .. 99]))
  check "opc: a font shorter than 32 bytes is XORed as far as it goes; a bad key is Nothing"
    (deobfuscateFont guid (BS.pack [1, 2, 3]) == Just (BS.pack [1 `xor` 0x88, 2 `xor` 0x77, 3 `xor` 0x66])
       && fmap BS.unpack (deobfuscateFont guid (BS.replicate 20 0)) == Just (take 20 (cycle (maybe [] id (fontKeyBytes guid))))
       && deobfuscateFont guid BS.empty == Just BS.empty
       && isNothing (deobfuscateFont "x" font) && isNothing (deobfuscateFont "{1234-}" (BS.pack [1])))

------------------------------------------------------------------------------
-- Which parts the driver reads (Fable review #2, N5)

-- A body that _rels/.rels names something other than document.xml must not
-- fall past the read caps behind hundreds of other parts.
partOrderTests :: (String -> Bool -> IO ()) -> IO ()
partOrderTests check = do
  let body = T.concat ["<w:document", nsDecl, "><w:body>", p "renamed body", "</w:body></w:document>"]
      pkgRels = rels [rel "rId1" "officeDocument" "word/main.xml"]
      filler = [ (T.pack ("word/header" ++ show i ++ ".xml"), "<w:hdr/>") | i <- [1 .. 400 :: Int] ]
      withOwnRels = [ ("_rels/.rels", pkgRels), ("word/main.xml", body)
                    , ("word/_rels/main.xml.rels", rels []) ] ++ filler
      noOwnRels = [ ("_rels/.rels", pkgRels), ("word/main.xml", body) ] ++ filler
      -- What the driver hands over: only the members it read, under the part cap.
      capped parts order =
        let m = M.fromList [ (k, TE.encodeUtf8 v) | (k, v) <- parts ]
            readable = S.fromList (take maxDocParts order)
        in Package (M.keys m) (\n -> if S.member n readable then M.lookup n m else Nothing)
      names1 = map fst withOwnRels
      names2 = map fst noOwnRels
      relsBytes = Just (TE.encodeUtf8 pkgRels)
      order1 = docxPartsToRead names1
      order2 = docxPartsToReadWith names2 relsBytes Nothing
      text dm = map parText (pars dm)
  check "parts: a renamed body with its own relationships ranks right after the package parts by name alone"
    (take 3 order1 == ["_rels/.rels", "word/main.xml", "word/_rels/main.xml.rels"]
       && length order1 == maxDocParts)
  check "parts: given _rels/.rels, the resolver's body ranks third whatever its name"
    (take 2 order2 == ["_rels/.rels", "word/main.xml"]
       && take 3 (docxPartsToReadWith names1 relsBytes Nothing) == ["_rels/.rels", "word/main.xml", "word/_rels/main.xml.rels"])
  check "parts: the renamed body survives the part cap and is the body the page view reads"
    (text (parseDocx (capped withOwnRels order1)) == ["renamed body"]
       && text (parseDocx (capped noOwnRels order2)) == ["renamed body"])
  let core5 = ["[Content_Types].xml", "_rels/.rels", "word/document.xml", "word/_rels/document.xml.rels", "word/styles.xml"]
      many = core5 ++ [ T.pack ("word/x" ++ show i ++ ".xml") | i <- [1 .. 3000 :: Int] ]
      picked = docxPartsToRead many
      firstListed = S.fromList [ T.pack ("word/x" ++ show i ++ ".xml") | i <- [1 .. maxDocParts - 5] ]
  check "parts: past the cap the named parts all stay and the rest are the first the directory lists"
    (length picked == maxDocParts && take 3 picked == take 3 core5
       && all (`elem` picked) core5 && all (`S.member` firstListed) (filter (`notElem` core5) picked))
  -- A relationships part spelt in another case still names the styles.
  let stx = stylesXml "<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"N\"><w:rPr><w:b/></w:rPr></w:style>"
      base0 = mkPkg [("word/styles.xml", stx)] [] (p "x")
      relsBytes0 = pkgRead base0 "word/_rels/document.xml.rels"
      renamed = Package (map (\n -> if n == "word/_rels/document.xml.rels" then "word/_rels/Document.XML.rels" else n) (pkgMembers base0))
                        (\n -> if n == "word/_rels/Document.XML.rels" then relsBytes0
                               else if n == "word/_rels/document.xml.rels" then Nothing else pkgRead base0 n)
  check "parts: a relationships part spelt in another case is still found"
    (map (map (rpBold . fst) . runsOf) (pars (parseDocx renamed)) == [[True]])
  check "parts: the order is unchanged for an ordinary package"
    (docxPartsToReadWith ["word/document.xml", "_rels/.rels", "word/styles.xml", "[Content_Types].xml"] Nothing Nothing
       == ["[Content_Types].xml", "_rels/.rels", "word/document.xml", "word/styles.xml"])

------------------------------------------------------------------------------
-- Styles and themes

themeXml :: T.Text
themeXml = T.concat
  [ "<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><a:themeElements>"
  , "<a:clrScheme name=\"x\"><a:dk1><a:sysClr val=\"windowText\" lastClr=\"000000\"/></a:dk1>"
  , "<a:lt1><a:srgbClr val=\"FFFFFF\"/></a:lt1><a:dk2><a:srgbClr val=\"1F497D\"/></a:dk2>"
  , "<a:lt2><a:srgbClr val=\"EEECE1\"/></a:lt2><a:accent1><a:srgbClr val=\"4F81BD\"/></a:accent1>"
  , "<a:accent2><a:srgbClr val=\"C0504D\"><a:lumMod val=\"50000\"/></a:srgbClr></a:accent2>"
  , "<a:accent3><a:srgbClr val=\"9BBB59\"/></a:accent3><a:accent4><a:srgbClr val=\"8064A2\"/></a:accent4>"
  , "<a:accent5><a:srgbClr val=\"4BACC6\"/></a:accent5><a:accent6><a:srgbClr val=\"F79646\"/></a:accent6>"
  , "<a:hlink><a:srgbClr val=\"0000FF\"/></a:hlink><a:folHlink><a:srgbClr val=\"800080\"/></a:folHlink></a:clrScheme>"
  , "<a:fontScheme name=\"f\"><a:majorFont><a:latin typeface=\"Major Sans\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/>"
  , "<a:font script=\"Jpan\" typeface=\"Major Mincho\"/></a:majorFont>"
  , "<a:minorFont><a:latin typeface=\"Minor Serif\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:minorFont></a:fontScheme>"
  , "</a:themeElements></a:theme>" ]

near :: Color -> (Int, Int, Int) -> Bool
near (Color r g b _) (r', g', b') =
  all (\(x, y) -> abs (round (x * 255) - y) <= 1) [(r, r'), (g, g'), (b, b')]

styleTests :: (String -> Bool -> IO ()) -> IO ()
styleTests check = do
  let st = T.concat
        [ "<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:asciiTheme=\"minorHAnsi\" w:hAnsiTheme=\"minorHAnsi\"/>"
        , "<w:sz w:val=\"22\"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after=\"160\" w:line=\"259\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults>"
        , "<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/></w:style>"
        , "<w:style w:type=\"paragraph\" w:styleId=\"A\"><w:basedOn w:val=\"Normal\"/><w:pPr><w:ind w:left=\"360\"/><w:jc w:val=\"center\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"28\"/></w:rPr></w:style>"
        , "<w:style w:type=\"paragraph\" w:styleId=\"B\"><w:basedOn w:val=\"A\"/><w:pPr><w:ind w:hanging=\"720\"/></w:pPr>"
        , "<w:rPr><w:rFonts w:asciiTheme=\"majorHAnsi\" w:hAnsiTheme=\"majorHAnsi\"/><w:color w:val=\"FF0000\" w:themeColor=\"accent1\" w:themeShade=\"80\"/></w:rPr></w:style>"
        , "<w:style w:type=\"character\" w:styleId=\"Em\"><w:rPr><w:i/><w:b w:val=\"0\"/></w:rPr></w:style>"
        , "<w:style w:type=\"paragraph\" w:styleId=\"Cyc1\"><w:basedOn w:val=\"Cyc2\"/><w:rPr><w:sz w:val=\"30\"/></w:rPr></w:style>"
        , "<w:style w:type=\"paragraph\" w:styleId=\"Cyc2\"><w:basedOn w:val=\"Cyc1\"/><w:rPr><w:i/></w:rPr></w:style>" ]
      body = T.concat
        [ p "plain"
        , "<w:p><w:pPr><w:pStyle w:val=\"B\"/><w:ind w:right=\"100\"/></w:pPr><w:r><w:t>b</w:t></w:r>"
        , "<w:r><w:rPr><w:rStyle w:val=\"Em\"/></w:rPr><w:t>em</w:t></w:r>"
        , "<w:r><w:rPr><w:rStyle w:val=\"Em\"/><w:b/><w:sz w:val=\"40\"/></w:rPr><w:t>direct</w:t></w:r></w:p>"
        , "<w:p><w:pPr><w:pStyle w:val=\"Cyc1\"/></w:pPr><w:r><w:t>cycle</w:t></w:r></w:p>"
        , "<w:p><w:pPr><w:pStyle w:val=\"Missing\"/></w:pPr><w:r><w:t>missing</w:t></w:r></w:p>" ]
      dm = parseDocx (mkPkg [("word/styles.xml", stylesXml st), ("word/theme/theme1.xml", themeXml)] [] body)
  case (pars dm, concatMap (map fst . runsOf) (pars dm)) of
    ([p0, p1, _, _], [r0, rb, rem', rd, rc, rm]) -> do
      let pp1 = parProps p1
      check "style: docDefaults and theme fonts reach a plain paragraph"
        (rpSizeHp r0 == 22 && rfAscii (rpFonts r0) == "Minor Serif" && rfHAnsi (rpFonts r0) == "Minor Serif"
           && ppSpaceAfter (parProps p0) == twipsT 160 && ppLine (parProps p0) == LineAuto 259)
      check "style: a basedOn chain merges attribute by attribute"
        (ppIndLeft pp1 == twipsT 360 && ppIndFirst pp1 == twipsT (-720) && ppIndRight pp1 == twipsT 100
           && ppAlign pp1 == AlCenter && ppSpaceAfter pp1 == twipsT 160)
      check "style: paragraph style run properties and theme colour with shade"
        (rpBold rb && rpSizeHp rb == 28 && rfAscii (rpFonts rb) == "Major Sans"
           && maybe False (`near` (0x25, 0x40, 0x62)) (rpColor rb))
      check "style: a character style over the paragraph style, then direct formatting"
        (rpItalic rem' && not (rpBold rem') && rpSizeHp rem' == 28 && rpBold rd && rpSizeHp rd == 40 && rpItalic rd)
      check "style: a basedOn cycle terminates and is noted"
        (rpSizeHp rc == 30 && rpItalic rc
           && any ("style inheritance" `T.isInfixOf`) (map T.pack (dmNotes dm)))
      check "style: an unknown style falls back to the default paragraph style"
        (rpSizeHp rm == 22)
      check "style: equal paragraph styles share an interned style number"
        (ppStyle (parProps p0) == ppStyle (parProps (pars dm !! 3)) && ppStyle pp1 /= ppStyle (parProps p0))
    _ -> check "style: four paragraphs of six runs" False
  check "style: the theme's accent with lumMod is resolved"
    (case drop 1 (thAccents (dmTheme dm)) of
       (c : _) -> near c (0x63, 0x25, 0x23)
       [] -> False)
  -- Theme East Asian font from the theme language.
  let set = T.concat ["<w:settings", nsDecl, "><w:themeFontLang w:val=\"en-US\" w:eastAsia=\"ja-JP\"/></w:settings>"]
      st2 = "<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:eastAsiaTheme=\"majorEastAsia\"/></w:rPr></w:rPrDefault></w:docDefaults>"
      dm2 = parseDocx (mkPkg [ ("word/styles.xml", stylesXml st2), ("word/theme/theme1.xml", themeXml)
                             , ("word/settings.xml", set) ] [] (p "x"))
  check "style: an empty theme EA face falls back to the script font for the theme language"
    (case concatMap runsOf (pars dm2) of
       [(r, _)] -> rfEastAsia (rpFonts r) == "Major Mincho" && rfAscii (rpFonts r) == "Times New Roman"
       _ -> False)
  check "style: run fonts are never empty with no styles at all"
    (case concatMap runsOf (pars (doc1 (p "x"))) of
       [(r, _)] -> all (not . T.null) [rfAscii (rpFonts r), rfHAnsi (rpFonts r), rfEastAsia (rpFonts r), rfCs (rpFonts r)]
                   && rpSizeHp r == 20
       _ -> False)
  -- Run properties: underline, highlight, shading, caps, spacing, position, scale, kern.
  let rbody = T.concat
        [ "<w:p><w:r><w:rPr><w:u w:val=\"double\" w:color=\"00FF00\"/><w:highlight w:val=\"yellow\"/>"
        , "<w:shd w:val=\"pct50\" w:color=\"000000\" w:fill=\"FFFFFF\"/><w:smallCaps/><w:dstrike/>"
        , "<w:spacing w:val=\"40\"/><w:position w:val=\"6\"/><w:w w:val=\"150\"/><w:kern w:val=\"28\"/>"
        , "<w:vertAlign w:val=\"superscript\"/><w:color w:val=\"auto\"/></w:rPr><w:t>x</w:t></w:r></w:p>" ]
  check "style: every run property reaches the model"
    (case concatMap runsOf (pars (doc1 rbody)) of
       [(r, _)] -> rpUnderline r == UlDouble && fmap (`near` (0, 255, 0)) (rpUlColor r) == Just True
                   && fmap (`near` (255, 255, 0)) (rpHighlight r) == Just True
                   && fmap (`near` (128, 128, 128)) (rpShade r) == Just True
                   && rpCaps r == CapsSmall && rpStrike r == StrikeDouble && rpSpacing r == twipsT 40
                   && rpPosition r == halfPtsT 6 && rpScale r == 150 && rpKernHp r == 28
                   && rpVertAlign r == VertSuper && rpColor r == Nothing
       _ -> False)
  -- Paragraph properties.
  let pbody = T.concat
        [ "<w:p><w:pPr><w:spacing w:before=\"0\" w:beforeAutospacing=\"1\" w:line=\"300\" w:lineRule=\"exact\"/>"
        , "<w:tabs><w:tab w:val=\"right\" w:pos=\"9000\" w:leader=\"dot\"/><w:tab w:val=\"left\" w:pos=\"1000\"/></w:tabs>"
        , "<w:pBdr><w:top w:val=\"single\" w:sz=\"8\" w:space=\"1\" w:color=\"FF0000\"/><w:bottom w:val=\"thinThickSmallGap\" w:sz=\"100\"/></w:pBdr>"
        , "<w:shd w:val=\"clear\" w:fill=\"DDDDDD\"/><w:keepNext/><w:contextualSpacing/><w:widowControl w:val=\"0\"/>"
        , "<w:outlineLvl w:val=\"1\"/></w:pPr><w:r><w:t>x</w:t></w:r></w:p>" ]
  check "style: paragraph properties, tabs ascending, borders clamped, autospacing"
    (case pars (doc1 pbody) of
       [x] -> let pp = parProps x
              in ppSpaceBefore pp == ptsT 14 && ppLine pp == LineExact (twipsT 300)
                 && map tsPos (ppTabs pp) == [twipsT 1000, twipsT 9000]
                 && map tsLeader (ppTabs pp) == [LeaderNone, LeaderDot]
                 && bdStyle (pbdTop (ppBorders pp)) == BsSingle && bdWidth (pbdTop (ppBorders pp)) == eighthPtsT 8
                 && bdStyle (pbdBottom (ppBorders pp)) == BsOther && bdWidth (pbdBottom (ppBorders pp)) == eighthPtsT 48
                 && fmap (`near` (0xdd, 0xdd, 0xdd)) (ppShade pp) == Just True
                 && ppKeepNext pp && ppContextual pp && not (ppWidowControl pp) && ppOutlineLvl pp == 1
       _ -> False)
  -- Tab clearing through the cascade.
  let tst = "<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"N\"><w:pPr><w:tabs><w:tab w:val=\"left\" w:pos=\"720\"/><w:tab w:val=\"left\" w:pos=\"1440\"/></w:tabs></w:pPr></w:style>"
      tdm = withStyles tst "<w:p><w:pPr><w:tabs><w:tab w:val=\"clear\" w:pos=\"720\"/></w:tabs></w:pPr></w:p>"
  check "style: a direct clear removes a style's tab stop"
    (map (map tsPos . ppTabs . parProps) (pars tdm) == [[twipsT 1440]])

------------------------------------------------------------------------------
-- Numbering

numXml :: T.Text
numXml = T.concat
  [ "<w:numbering", nsDecl, ">"
  , "<w:abstractNum w:abstractNumId=\"0\">"
  , "<w:lvl w:ilvl=\"0\"><w:start w:val=\"1\"/><w:numFmt w:val=\"decimal\"/><w:lvlText w:val=\"%1.\"/>"
  , "<w:pPr><w:ind w:left=\"720\" w:hanging=\"360\"/><w:tabs><w:tab w:val=\"num\" w:pos=\"720\"/></w:tabs></w:pPr></w:lvl>"
  , "<w:lvl w:ilvl=\"1\"><w:start w:val=\"1\"/><w:numFmt w:val=\"lowerLetter\"/><w:lvlText w:val=\"%1.%2)\"/><w:suff w:val=\"space\"/>"
  , "<w:rPr><w:b/></w:rPr></w:lvl>"
  , "<w:lvl w:ilvl=\"2\"><w:start w:val=\"3\"/><w:numFmt w:val=\"upperRoman\"/><w:lvlText w:val=\"%3\"/><w:isLgl/></w:lvl>"
  , "</w:abstractNum>"
  , "<w:abstractNum w:abstractNumId=\"1\"><w:lvl w:ilvl=\"0\"><w:numFmt w:val=\"bullet\"/><w:lvlText w:val=\"\xF0B7\"/>"
  , "<w:rPr><w:rFonts w:ascii=\"Symbol\" w:hAnsi=\"Symbol\"/></w:rPr></w:lvl></w:abstractNum>"
  , "<w:abstractNum w:abstractNumId=\"2\"><w:numStyleLink w:val=\"ListStyle\"/></w:abstractNum>"
  , "<w:abstractNum w:abstractNumId=\"3\"><w:lvl w:ilvl=\"0\"><w:start w:val=\"1\"/><w:numFmt w:val=\"upperLetter\"/><w:lvlText w:val=\"(%1)\"/></w:lvl></w:abstractNum>"
  , "<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>"
  , "<w:num w:numId=\"2\"><w:abstractNumId w:val=\"1\"/></w:num>"
  , "<w:num w:numId=\"3\"><w:abstractNumId w:val=\"0\"/><w:lvlOverride w:ilvl=\"0\"><w:startOverride w:val=\"10\"/></w:lvlOverride></w:num>"
  , "<w:num w:numId=\"4\"><w:abstractNumId w:val=\"2\"/></w:num>"
  , "<w:num w:numId=\"5\"><w:abstractNumId w:val=\"3\"/></w:num>"
  , "<w:num w:numId=\"6\"><w:abstractNumId w:val=\"77\"/></w:num>"
  , "</w:numbering>" ]

numbered :: Int -> Int -> T.Text -> T.Text
numbered n l t = T.concat [ "<w:p><w:pPr><w:numPr><w:ilvl w:val=\"", T.pack (show l), "\"/><w:numId w:val=\""
                          , T.pack (show n), "\"/></w:numPr></w:pPr><w:r><w:t>", t, "</w:t></w:r></w:p>" ]

numberingTests :: (String -> Bool -> IO ()) -> IO ()
numberingTests check = do
  let st = stylesXml "<w:style w:type=\"numbering\" w:styleId=\"ListStyle\"><w:pPr><w:numPr><w:numId w:val=\"5\"/></w:numPr></w:pPr></w:style>"
      body = T.concat
        [ numbered 1 0 "a", numbered 1 1 "b", numbered 1 1 "c", numbered 1 0 "d", numbered 1 1 "e"
        , numbered 1 2 "f", numbered 2 0 "bullet", numbered 3 0 "restart", numbered 1 0 "continues"
        , numbered 4 0 "linked", numbered 4 0 "linked2", numbered 6 0 "dangling", numbered 0 0 "none", p "plain" ]
      dm = parseDocx (mkPkg [("word/numbering.xml", numXml), ("word/styles.xml", st)] [] body)
      labels = map (fmap llText . parList) (pars dm)
  check "numbering: labels are resolved in document order"
    (labels == [ Just "1.", Just "1.a)", Just "1.b)", Just "2.", Just "2.a)", Just "3", Just "\xF0B7"
               , Just "10.", Just "11.", Just "(A)", Just "(B)", Nothing, Nothing, Nothing ])
  case pars dm of
    (x0 : x1 : _ : _ : _ : _ : xb : _) -> do
      check "numbering: a level's indents and tab merge into the paragraph"
        (ppIndLeft (parProps x0) == twipsT 720 && ppIndFirst (parProps x0) == twipsT (-360)
           && map tsPos (ppTabs (parProps x0)) == [twipsT 720])
      check "numbering: a level's run properties, suffix and level"
        (fmap (rpBold . llProps) (parList x1) == Just True && fmap llSuffix (parList x1) == Just SuffixSpace
           && fmap llLevel (parList x1) == Just 1 && fmap llSuffix (parList x0) == Just SuffixTab)
      check "numbering: a symbol bullet keeps its font"
        (fmap (rfAscii . rpFonts . llProps) (parList xb) == Just "Symbol")
    _ -> check "numbering: paragraphs" False
  -- A numbering link cycle terminates.
  let cyc = T.concat [ "<w:numbering", nsDecl, ">"
                     , "<w:abstractNum w:abstractNumId=\"0\"><w:numStyleLink w:val=\"S\"/></w:abstractNum>"
                     , "<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num></w:numbering>" ]
      cst = stylesXml "<w:style w:type=\"numbering\" w:styleId=\"S\"><w:pPr><w:numPr><w:numId w:val=\"1\"/></w:numPr></w:pPr></w:style>"
      cdm = parseDocx (mkPkg [("word/numbering.xml", cyc), ("word/styles.xml", cst)] [] (numbered 1 0 "x"))
  check "numbering: a numStyleLink cycle terminates" (length (pars cdm) == 1)
  check "numbering: formatNumber is the one numeral formatter"
    (formatNumber NfUpperRoman 1994 == "MCMXCIV" && formatNumber NfLowerLetter 28 == "bb")

------------------------------------------------------------------------------
-- Runs, hidden text, cutting, interning

runTests :: (String -> Bool -> IO ()) -> IO ()
runTests check = do
  let body = T.concat
        [ "<w:p><w:r><w:t xml:space=\"preserve\">keep </w:t></w:r>"
        , "<w:r><w:rPr><w:vanish/></w:rPr><w:t>hidden</w:t></w:r>"
        , "<w:del w:id=\"1\"><w:r><w:delText>deleted</w:delText></w:r></w:del>"
        , "<w:moveFrom w:id=\"2\"><w:r><w:t>moved</w:t></w:r></w:moveFrom>"
        , "<w:ins w:id=\"3\"><w:r><w:t>inserted</w:t></w:r></w:ins>"
        , "<w:hyperlink r:id=\"x\"><w:r><w:t>link</w:t></w:r></w:hyperlink>"
        , "<w:r><w:rPr><w:webHidden/></w:rPr><w:t>web</w:t></w:r>"
        , "<w:sdt><w:sdtPr><w:alias w:val=\"x\"/></w:sdtPr><w:sdtContent><w:r><w:t>sdt</w:t></w:r></w:sdtContent></w:sdt>"
        , "<w:smartTag><w:r><w:t>tag</w:t></w:r></w:smartTag></w:p>"
        , "<w:p><w:r><w:rPr><w:vanish/></w:rPr><w:t>all hidden</w:t></w:r></w:p>" ]
      dm = doc1 body
  check "runs: hidden, deleted and moved-from text is dropped; inserted and webHidden kept"
    (map parText (pars dm) == ["keep insertedlinkwebsdttag", ""])
  check "runs: adjacent equal runs are merged"
    (case pars dm of
       (x : _) -> Seq.length (parInlines x) == 1
       [] -> False)
  check "runs: a paragraph whose text is all hidden keeps its ordinal"
    (bodyParOrds dm == [0, 1] && dmParCount dm == 2)
  let long = T.replicate 5000 "a"
      dmL = doc1 (p long)
  check "runs: a long run is cut at maxRunChars"
    (case pars dmL of
       [x] -> map (T.length . snd) (runsOf x) == [2048, 2048, 904] && T.concat (map snd (runsOf x)) == long
       _ -> False)
  let comb = T.concat [T.replicate 2046 "a", "e\x0301\x0301\x0301", T.replicate 10 "b"]
  check "runs: a cut never puts a combining mark at the start of a piece"
    (case pars (doc1 (p comb)) of
       [x] -> let ps = map snd (runsOf x)
              in T.concat ps == comb && length ps == 2 && T.length (head ps) == 2046
                 && all (\t -> not (isComb (T.head t))) ps
       _ -> False)
  let specials = T.concat
        [ "<w:p><w:r><w:t>a</w:t><w:tab/><w:t>b</w:t><w:br/><w:br w:type=\"page\"/><w:br w:type=\"column\"/>"
        , "<w:br w:type=\"textWrapping\" w:clear=\"all\"/><w:cr/><w:noBreakHyphen/><w:softHyphen/>"
        , "<w:sym w:font=\"Wingdings\" w:char=\"F0E8\"/><w:ptab w:alignment=\"right\" w:relativeTo=\"margin\" w:leader=\"dot\"/></w:r></w:p>" ]
  check "runs: tabs, breaks, hyphens, symbols and absolute tabs"
    (case pars (doc1 specials) of
       [x] -> case toList (parInlines x) of
         [ IRun _ "a", ITab _, IRun _ "b", IBreak _ (BrLine ClearNone), IBreak _ BrPage, IBreak _ BrColumn
           , IBreak _ (BrLine ClearAll), IBreak _ (BrLine ClearNone), IRun _ "\x2011\x00AD", IRun sr "\xF0E8"
           , IPTab _ (PTab AlRight PTabMargin LeaderDot) ] -> rfAscii (rpFonts sr) == "Wingdings"
         _ -> False
       _ -> False)
  -- Interning.
  let same = T.concat [ "<w:p><w:pPr><w:jc w:val=\"center\"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>x</w:t></w:r></w:p>"
                      , "<w:p><w:pPr><w:jc w:val=\"center\"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>y</w:t></w:r></w:p>" ]
      dmS = doc1 same
  shared <- case pars dmS of
    [a, b] -> case (runsOf a, runsOf b) of
      ([(ra, _)], [(rb, _)]) -> do
        s1 <- sameObj (parProps a) (parProps b)
        s2 <- sameObj ra rb
        s3 <- sameObj (rpFonts ra) (rpFonts (parMark a))
        pure (s1 && s2 && s3)
      _ -> pure False
    _ -> pure False
  check "runs: equal ParProps, RunProps and RunFonts are interned" shared
  where
    isComb c = c >= '\x0300' && c <= '\x036F'

------------------------------------------------------------------------------
-- Tables

tableTests :: (String -> Bool -> IO ()) -> IO ()
tableTests check = do
  let tc pr t = T.concat ["<w:tc><w:tcPr>", pr, "</w:tcPr>", p t, "</w:tc>"]
      tbl = T.concat
        [ "<w:tbl><w:tblPr><w:tblStyle w:val=\"Grid\"/><w:tblW w:w=\"5000\" w:type=\"pct\"/><w:jc w:val=\"center\"/>"
        , "<w:tblLook w:firstRow=\"1\" w:lastRow=\"0\" w:firstColumn=\"0\" w:lastColumn=\"0\" w:noHBand=\"1\" w:noVBand=\"1\"/></w:tblPr>"
        , "<w:tblGrid><w:gridCol w:w=\"1000\"/><w:gridCol w:w=\"2000\"/><w:gridCol w:w=\"3000\"/></w:tblGrid>"
        , "<w:tr><w:trPr><w:tblHeader/></w:trPr>", tc "<w:gridSpan w:val=\"2\"/>" "h1", tc "" "h2", "</w:tr>"
        , "<w:tr><w:trPr><w:tblHeader/><w:cantSplit/><w:trHeight w:val=\"400\" w:hRule=\"exact\"/></w:trPr>"
        , tc "<w:vMerge w:val=\"restart\"/><w:shd w:val=\"clear\" w:fill=\"FF0000\"/>" "m", tc "" "x", tc "" "y", "</w:tr>"
        , "<w:tr><w:trPr><w:tblHeader/></w:trPr>", tc "<w:vMerge/>" "", tc "<w:textDirection w:val=\"btLr\"/><w:vAlign w:val=\"center\"/>" "z"
        , "<w:tc><w:tcPr><w:tcBorders><w:top w:val=\"double\" w:sz=\"12\"/></w:tcBorders></w:tcPr></w:tc></w:tr>"
        , "<w:tr><w:trPr><w:gridBefore w:val=\"1\"/></w:trPr>", tc "<w:gridSpan w:val=\"1000000\"/>" "wide", "</w:tr>"
        , "</w:tbl>" ]
      st = stylesXml (T.concat
        [ "<w:style w:type=\"table\" w:styleId=\"Grid\"><w:tblPr><w:tblBorders>"
        , "<w:top w:val=\"single\" w:sz=\"4\"/><w:bottom w:val=\"single\" w:sz=\"4\"/><w:left w:val=\"single\" w:sz=\"4\"/>"
        , "<w:right w:val=\"single\" w:sz=\"4\"/><w:insideH w:val=\"dotted\" w:sz=\"4\"/><w:insideV w:val=\"dashed\" w:sz=\"4\"/>"
        , "</w:tblBorders><w:tblCellMar><w:left w:w=\"50\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr>"
        , "<w:tblStylePr w:type=\"firstRow\"><w:rPr><w:b/></w:rPr><w:tcPr><w:shd w:val=\"clear\" w:fill=\"00FF00\"/></w:tcPr></w:tblStylePr>"
        , "</w:style>" ])
      dm = parseDocx (mkPkg [("word/styles.xml", st)] [] (tbl <> p "after"))
  case toList (dmBlocks dm) of
    [BTable t, BPar _] -> do
      let rows = toList (tblRows t)
          cells = map (toList . rowCells) rows
      check "table: grid, width and alignment"
        (tblGrid t == map twipsT [1000, 2000, 3000] && tblWidth t == TwPct 5000 && tblAlign t == AlCenter)
      check "table: gridSpan and absolute grid columns, clamped to the grid"
        (map (map (\c -> (cellGridCol c, cellGridSpan c))) cells
           == [[(0, 2), (2, 1)], [(0, 1), (1, 1), (2, 1)], [(0, 1), (1, 1), (2, 1)], [(1, 2)]]
         && rowGridBefore (rows !! 3) == 1)
      check "table: vMerge becomes a row span with a covered cell"
        (map cellRowSpan (cells !! 1) == [2, 1, 1] && map cellRowSpan (cells !! 2) == [0, 1, 1]
           && Seq.null (cellBlocks (head (cells !! 2))))
      check "table: an empty uncovered cell gets a synthesised paragraph"
        (Seq.length (cellBlocks (cells !! 2 !! 2)) == 1)
      check "table: header rows only in a leading run; cantSplit and exact height"
        (map rowHeader rows == [True, True, True, False] && rowCantSplit (rows !! 1)
           && rowHeight (rows !! 1) == RhExact (twipsT 400))
      check "table: borders are distributed by position (outer vs insideH/insideV) with tcBorders on top"
        (let c00 = head (head cells); c11 = cells !! 1 !! 1; c22 = cells !! 2 !! 2
         in bdStyle (cbTop (cellBorders c00)) == BsSingle && bdStyle (cbBottom (cellBorders c00)) == BsDotted
            && bdStyle (cbLeft (cellBorders c11)) == BsDashed && bdStyle (cbTop (cellBorders c22)) == BsDouble
            && bdStyle (cbRight (cellBorders c22)) == BsSingle
            && bdStyle (cbBottom (cellBorders (cells !! 3 !! 0))) == BsSingle)
      check "table: conditional first-row formatting (run and shading), cell shading, margins"
        (let c00 = head (head cells); c10 = head (cells !! 1)
             bold c = [ rpBold r | BPar x <- toList (cellBlocks c), (r, _) <- runsOf x ]
         in bold c00 == [True] && bold (cells !! 1 !! 1) == [False]
            && fmap (`near` (0, 255, 0)) (cellShade c00) == Just True
            && fmap (`near` (255, 0, 0)) (cellShade c10) == Just True
            && cmLeft (cellMar c00) == twipsT 50 && cmRight (cellMar c00) == twipsT 108)
      check "table: text direction and vertical alignment"
        (cellTextDir (cells !! 2 !! 1) == TdBtLr && cellVAlign (cells !! 2 !! 1) == VaCenter)
      check "table: cell paragraphs carry ordinals in document order"
        (bodyParOrds dm == [0, 1, 2, 3, 4, 5, 6, 6, 7, 8] || isNonDecreasing (bodyParOrds dm))
    _ -> check "table: one table and a paragraph" False
  -- Nesting cap.
  let nest :: Int -> T.Text
      nest 0 = p "deep"
      nest k = "<w:tbl><w:tr><w:tc>" <> nest (k - 1) <> "</w:tc></w:tr></w:tbl>"
      dmN = doc1 (nest 20)
  check "table: nesting is cut at maxTableNestDepth and the text survives"
    (maxDepth (dmBlocks dmN) <= maxTableNestDepth && maxDepth (dmBlocks dmN) == maxTableNestDepth
       && T.isInfixOf "deep" (allText dmN))
  -- A huge declared grid.
  let wide = "<w:tbl><w:tblGrid>" <> T.replicate 1000 "<w:gridCol w:w=\"10\"/>" <> "</w:tblGrid><w:tr>"
             <> T.replicate 100 ("<w:tc>" <> p "c" <> "</w:tc>") <> "</w:tr></w:tbl>"
  check "table: a grid and a row wider than 63 columns are cut to 63"
    (case toList (dmBlocks (doc1 wide)) of
       [BTable t] -> length (tblGrid t) == maxTableCols && Seq.length (rowCells (Seq.index (tblRows t) 0)) == maxTableCols
       _ -> False)
  where
    isNonDecreasing xs = and (zipWith (<=) xs (drop 1 xs))

maxDepth :: Seq.Seq Block -> Int
maxDepth = maximum . (0 :) . map d . toList
  where
    d b = case b of
      BPar _ -> 0
      BTable t -> 1 + maximum (0 : [ maxDepth (cellBlocks c) | r <- toList (tblRows t), c <- toList (rowCells r) ])

allText :: DocModel -> T.Text
allText dm = T.concat (map blockText (toList (dmBlocks dm)))

blockText :: Block -> T.Text
blockText b = case b of
  BPar x -> parText x
  BTable t -> T.concat [ blockText b' | r <- toList (tblRows t), c <- toList (rowCells r), b' <- toList (cellBlocks c) ]

------------------------------------------------------------------------------
-- Sections

sectionTests :: (String -> Bool -> IO ()) -> IO ()
sectionTests check = do
  let hdr t = T.concat ["<w:hdr", nsDecl, ">", p t, "</w:hdr>"]
      ftr t = T.concat ["<w:ftr", nsDecl, ">", p t, "</w:ftr>"]
      sp1 = T.concat
        [ "<w:sectPr><w:headerReference w:type=\"default\" r:id=\"h1\"/><w:headerReference w:type=\"first\" r:id=\"h2\"/>"
        , "<w:footerReference w:type=\"default\" r:id=\"f1\"/><w:titlePg/>"
        , "<w:pgSz w:w=\"11906\" w:h=\"16838\"/><w:pgMar w:top=\"1440\" w:right=\"1000\" w:bottom=\"-1440\" w:left=\"1000\" w:header=\"708\" w:footer=\"708\" w:gutter=\"500\"/>"
        , "<w:cols w:num=\"2\" w:space=\"720\" w:sep=\"1\"/><w:docGrid w:type=\"lines\" w:linePitch=\"360\"/>"
        , "<w:pgNumType w:start=\"5\" w:fmt=\"lowerRoman\"/></w:sectPr>" ]
      body = T.concat
        [ p "one", "<w:p><w:pPr>", sp1, "</w:pPr><w:r><w:t>two</w:t></w:r></w:p>"
        , p "three"
        , "<w:p><w:pPr><w:sectPr><w:type w:val=\"evenPage\"/><w:headerReference w:type=\"even\" r:id=\"h3\"/><w:pgSz w:w=\"0\" w:h=\"999999999\"/></w:sectPr></w:pPr></w:p>"
        , "<w:sectPr><w:type w:val=\"continuous\"/><w:headerReference w:type=\"default\" r:id=\"h3\"/><w:pgSz w:w=\"15840\" w:h=\"12240\" w:orient=\"landscape\"/></w:sectPr>" ]
      pkg = mkPkg [ ("word/header1.xml", hdr "H1"), ("word/header2.xml", hdr "H2"), ("word/header3.xml", hdr "H3")
                  , ("word/footer1.xml", ftr "F1") ]
                  [ rel "h1" "header" "header1.xml", rel "h2" "header" "header2.xml", rel "h3" "header" "header3.xml"
                  , rel "f1" "footer" "footer1.xml" ] body
      dm = parseDocx pkg
      secs = toList (dmSections dm)
      story i = maybe "" (T.concat . map blockText . toList) (IM.lookup i (dmHdrFtrs dm))
  check "section: sectPr in pPr ends a section; the body sectPr describes the last"
    (map (\s -> (secStart s, secCount s)) secs == [(0, 2), (2, 2), (4, 1)])
  case secs of
    [s1, s2, s3] -> do
      let a = secProps s1; b = secProps s2; c = secProps s3
      check "section: page size, margins with the gutter folded in, negative margin is fixed"
        (spPageW a == twipsT 11906 && spMarL a == twipsT 1500 && spMarR a == twipsT 1000
           && spFixedB a && spMarB a == twipsT 1440 && not (spFixedT a))
      check "section: columns, separator, grid, page numbering, title page"
        (length (spCols a) == 2 && spColSep a && spGrid a == DocGrid GridLines (twipsT 360)
           && spPgNum a == PgNum (Just 5) NfLowerRoman && spTitlePg a)
      check "section: break types; the first section always begins on a new page"
        (spBreak a == SbNextPage && spBreak b == SbEvenPage && spBreak c == SbContinuous)
      check "section: page geometry is sanitised"
        (spPageW b == twip64PerInch `div` 10 && spPageH b == 22 * twip64PerInch && sanitizeSect b == b
           && spPageW c == twipsT 15840)
      check "section: headers and footers are inherited per kind"
        (fmap story (hfHdrDefault (spHdrFtr a)) == Just "H1" && fmap story (hfHdrFirst (spHdrFtr a)) == Just "H2"
           && fmap story (hfFtrDefault (spHdrFtr a)) == Just "F1"
           && fmap story (hfHdrDefault (spHdrFtr b)) == Just "H1" && fmap story (hfHdrEven (spHdrFtr b)) == Just "H3"
           && fmap story (hfHdrFirst (spHdrFtr b)) == Just "H2"
           && fmap story (hfHdrDefault (spHdrFtr c)) == Just "H3" && hfHdrEven (spHdrFtr a) == Nothing)
      check "section: a header part shared by two sections is stored once"
        (IM.size (dmHdrFtrs dm) == 4)
    _ -> check "section: three sections" False
  check "section: header paragraphs carry ordinal -1"
    (all (\s -> all (\b -> case b of { BPar x -> parOrd x == -1; _ -> True }) (toList s)) (IM.elems (dmHdrFtrs dm)))
  let dmE = doc1 (T.concat ["<w:p><w:pPr><w:sectPr/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>", "<w:sectPr/>"])
  check "section: an empty trailing section gets a synthesised paragraph repeating the ordinal"
    (map secCount (toList (dmSections dmE)) == [1, 1] && bodyParOrds dmE == [0, 0] && dmParCount dmE == 1)
  check "section: an empty document has one empty section"
    (map secCount (toList (dmSections (doc1 ""))) == [0] && dmParCount (doc1 "") == 0)

------------------------------------------------------------------------------
-- Fields

fieldTests :: (String -> Bool -> IO ()) -> IO ()
fieldTests check = do
  let fc t = "<w:r><w:fldChar w:fldCharType=\"" <> t <> "\"/></w:r>"
      it t = "<w:r><w:instrText xml:space=\"preserve\">" <> t <> "</w:instrText></w:r>"
      tx t = "<w:r><w:t>" <> t <> "</w:t></w:r>"
      body = T.concat
        [ "<w:p>", tx "Page ", fc "begin", it " PAGE \\* roman ", fc "separate", tx "3", fc "end"
        , tx " of ", "<w:fldSimple w:instr=\" NUMPAGES \">", tx "9", "</w:fldSimple>"
        , tx " ", fc "begin", it "SECTIONPAGES", fc "end", "</w:p>"
        , "<w:p>", fc "begin", it " HYPERLINK \"http://x\" ", fc "separate", tx "click", fc "end"
        , fc "begin", it " DATE ", fc "separate", tx "2020-01-01", fc "end", "</w:p>"
        , "<w:p>", fc "begin", it " TITLE ", fc "separate", tx "old title", fc "end"
        , "<w:fldSimple w:instr=\"AUTHOR\">", tx "old author", "</w:fldSimple></w:p>"
        , "<w:p>", fc "begin", it " REF x ", fc "begin", it " PAGE ", fc "separate", tx "1", fc "end"
        , fc "separate", tx "outer result", fc "end", "</w:p>"
        , "<w:p>", fc "begin", it " TOC ", fc "separate", tx "toc1", "</w:p>", p "toc2"
        , "<w:p>", tx "toc3", fc "end", tx " after", "</w:p>"
        , "<w:p><w:r><w:pgNum/></w:r></w:p>" ]
      core = T.concat [ "<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\""
                      , " xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>New Title</dc:title><dc:creator>Ann</dc:creator></cp:coreProperties>" ]
      pkg0 = mkPkg [("docProps/core.xml", core)] [] body
      dm = parseDocx pkg0
      ps = pars dm
  check "fields: PAGE, NUMPAGES and SECTIONPAGES become IField with their cached text and format"
    (case ps of
       (x : _) -> [ (f, fmt, c) | IField _ f fmt c <- toList (parInlines x) ]
                    == [(FldPage, Just NfLowerRoman, "3"), (FldNumPages, Nothing, "9"), (FldSectionPages, Nothing, "")]
                  && parText x == "Page 3 of 9 "
       [] -> False)
  check "fields: other fields are their cached result"
    (map parText (take 1 (drop 1 ps)) == ["click2020-01-01"])
  check "fields: TITLE and AUTHOR are the core properties' text"
    (map parText (take 1 (drop 2 ps)) == ["New TitleAnn"] && dmCore dm == CoreProps "New Title" "Ann")
  check "fields: a field inside another field's code shows nothing; the outer result shows"
    (map parText (take 1 (drop 3 ps)) == ["outer result"])
  check "fields: a field result may span paragraphs"
    (map parText (take 3 (drop 4 ps)) == ["toc1", "toc2", "toc3 after"])
  check "fields: w:pgNum is a PAGE field"
    (case drop 7 ps of
       (x : _) -> [ f | IField _ f _ _ <- toList (parInlines x) ] == [FldPage]
       [] -> False)
  let deep = "<w:p>" <> T.concat (replicate 10000 (fc "begin")) <> tx "x" <> T.concat (replicate 10000 (fc "end")) <> "</w:p>" <> p "after"
  check "fields: 10 000 nested fldChar begins are bounded and the next paragraph reads"
    (map parText (pars (doc1 deep)) == ["", "after"])
  let unclosed = "<w:p>" <> fc "begin" <> it " PAGE " <> "</w:p>" <> p "rest"
  check "fields: an unclosed field hides no more than its story"
    (length (pars (doc1 unclosed)) == 2)

------------------------------------------------------------------------------
-- Notes

noteTests :: (String -> Bool -> IO ()) -> IO ()
noteTests check = do
  let fn = T.concat
        [ "<w:footnotes", nsDecl, ">"
        , "<w:footnote w:type=\"separator\" w:id=\"-1\"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>"
        , "<w:footnote w:type=\"continuationSeparator\" w:id=\"0\"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>"
        , "<w:footnote w:id=\"1\"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t>Note one</w:t></w:r>"
        , "<w:r><w:footnoteReference w:id=\"2\"/></w:r></w:p></w:footnote>"
        , "<w:footnote w:id=\"2\"><w:p><w:r><w:t>Note two</w:t></w:r></w:p></w:footnote></w:footnotes>" ]
      en = T.concat
        [ "<w:endnotes", nsDecl, "><w:endnote w:id=\"5\"><w:p><w:r><w:t>E5</w:t></w:r></w:p></w:endnote>"
        , "<w:endnote w:id=\"6\"><w:p><w:r><w:t>E6</w:t></w:r></w:p></w:endnote>"
        , "<w:endnote w:id=\"7\"><w:p><w:r><w:t>E7</w:t></w:r></w:p></w:endnote></w:endnotes>" ]
      hdr = T.concat ["<w:hdr", nsDecl, "><w:p><w:r><w:footnoteReference w:id=\"1\"/></w:r><w:r><w:t>H</w:t></w:r></w:p></w:hdr>"]
      ref k i = "<w:r><w:" <> k <> "Reference w:id=\"" <> i <> "\"/></w:r>"
      body = T.concat
        [ "<w:p>", ref "footnote" "1", ref "footnote" "99", ref "endnote" "6"
        , "<w:r><w:endnoteReference w:customMarkFollows=\"1\" w:id=\"7\"/><w:t>*</w:t></w:r>", ref "endnote" "5"
        , "<w:r><w:footnoteReference w:id=\"0\"/></w:r></w:p>"
        , "<w:p><w:pPr><w:sectPr><w:headerReference w:type=\"default\" r:id=\"h\"/><w:endnotePr><w:numRestart w:val=\"eachSect\"/></w:endnotePr></w:sectPr></w:pPr>"
        , ref "endnote" "5", "</w:p>", "<w:p>", ref "endnote" "6", "</w:p>"
        , "<w:sectPr><w:endnotePr><w:numStart w:val=\"4\"/><w:numRestart w:val=\"eachSect\"/></w:endnotePr></w:sectPr>" ]
      dm = parseDocx (mkPkg [ ("word/footnotes.xml", fn), ("word/endnotes.xml", en), ("word/header1.xml", hdr) ]
                            [rel "h" "header" "header1.xml"] body)
      inls = concatMap (toList . parInlines) (pars dm)
  check "notes: separator notes are not stored; note bodies are"
    (IM.keys (dmFootnotes dm) == [1, 2] && IM.keys (dmEndnotes dm) == [5, 6, 7])
  check "notes: references in the body; dangling and separator references dropped"
    ([ i | IFootnoteRef _ i _ <- inls ] == [1])
  check "notes: references inside notes and headers are dropped, the note mark is kept"
    (not (any isRef (concatMap storyInl (IM.elems (dmFootnotes dm))))
       && not (any isRef (concatMap storyInl (IM.elems (dmHdrFtrs dm))))
       && any isMark (concatMap storyInl (IM.elems (dmFootnotes dm))))
  check "notes: endnotes are numbered per section in reference order, a custom mark takes none"
    ([ (i, k, m) | IEndnoteRef _ i k m <- inls ]
       == [(6, 1, Nothing), (7, 0, Just "*"), (5, 2, Nothing), (5, 2, Nothing), (6, 4, Nothing)]
     && map (map (\e -> (seNote e, seNumber e)) . toList . secEndnotes) (toList (dmSections dm))
          == [[(6, 1), (7, 0), (5, 2)], [(6, 4)]])
  check "notes: note paragraphs carry ordinal -1"
    (all (\b -> case b of { BPar x -> parOrd x == -1; _ -> True }) (concatMap toList (IM.elems (dmFootnotes dm))))
  where
    storyInl s = concat [ toList (parInlines x) | BPar x <- toList s ]
    isRef i = case i of
      IFootnoteRef {} -> True
      IEndnoteRef {} -> True
      _ -> False
    isMark i = case i of
      INoteMark _ -> True
      _ -> False

------------------------------------------------------------------------------
-- Objects

objectTests :: (String -> Bool -> IO ()) -> IO ()
objectTests check = do
  let pic rid = T.concat
        [ "<pic:pic><pic:nvPicPr><pic:cNvPr id=\"1\" name=\"p\"/><pic:cNvPicPr/></pic:nvPicPr>"
        , "<pic:blipFill><a:blip r:embed=\"", rid, "\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>"
        , "<pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"914400\" cy=\"457200\"/></a:xfrm>"
        , "<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic>" ]
      graphic inner = "<a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">" <> inner <> "</a:graphicData></a:graphic>"
      inline rid = T.concat [ "<w:r><w:drawing><wp:inline><wp:extent cx=\"914400\" cy=\"457200\"/><wp:docPr id=\"1\" name=\"x\"/>"
                            , graphic (pic rid), "</wp:inline></w:drawing></w:r>" ]
      anchor = T.concat
        [ "<w:r><w:drawing><wp:anchor distT=\"0\" distB=\"0\" distL=\"114300\" distR=\"114300\" simplePos=\"0\" relativeHeight=\"5\""
        , " behindDoc=\"1\" locked=\"0\" layoutInCell=\"1\" allowOverlap=\"1\"><wp:simplePos x=\"0\" y=\"0\"/>"
        , "<wp:positionH relativeFrom=\"page\"><wp:posOffset>914400</wp:posOffset></wp:positionH>"
        , "<wp:positionV relativeFrom=\"margin\"><wp:align>center</wp:align></wp:positionV>"
        , "<wp:extent cx=\"1828800\" cy=\"914400\"/><wp:wrapTight wrapText=\"bothSides\"><wp:wrapPolygon edited=\"0\"><wp:start x=\"0\" y=\"0\"/></wp:wrapPolygon></wp:wrapTight>"
        , "<wp:docPr id=\"2\" name=\"y\"/>", graphic (pic "img"), "</wp:anchor></w:drawing></w:r>" ]
      math = "<m:oMath><m:r><m:t>x</m:t></m:r><m:sSup><m:e><m:r><m:t>y</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup></m:oMath>"
      body = T.concat [ "<w:p>", inline "img", inline "ext", inline "nope", "</w:p>"
                      , "<w:p><w:r><w:t>a</w:t></w:r>", anchor, "<w:r><w:t>b</w:t></w:r>", math, "</w:p>"
                      , "<w:p><m:oMathPara>", math, "</m:oMathPara></w:p>" ]
      pkg = mkPkg [] [ rel "img" "image" "media/image1.png"
                     , "<Relationship Id=\"ext\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"file:///etc/passwd\" TargetMode=\"External\"/>"
                     , rel "nope" "image" "media/none.png" ] body
      dm = parseDocx pkg
  case pars dm of
    [x0, x1, x2] -> do
      let objs = [ (w, h, o) | IObject (InlineObj _ w h o) <- toList (parInlines x0) ]
      check "objects: an inline picture is an ObjImage of its canonical member with its extent"
        (case objs of
           ((w, h, ObjImage r) : _) -> imPart r == "word/media/image1.png" && w == emuToTwip64 914400 && h == emuToTwip64 457200
           _ -> False)
      check "objects: external and missing pictures never become an ImageRef to them"
        (length objs == 3 && all (\(_, _, o) -> all ((== "word/media/image1.png") . imPart) (objectImages o)) objs)
      check "objects: an anchored picture is a float with exactly one anchor"
        (case (toList (parFloats x1), [ i | IAnchor i <- toList (parInlines x1) ]) of
           ([fo], [0]) -> foBehind fo && foZ fo == 5 && foWrap fo == WrapTight WsBoth
                          && foPosH fo == FloatPos RelPage (FpOffset (emuToTwip64 914400))
                          && foPosV fo == FloatPos RelMargin (FpAlign FaCenter)
                          && foDistL fo == emuToTwip64 114300 && foW fo == emuToTwip64 1828800
           _ -> False)
      check "objects: inline and display equations reach the math parser"
        (length [ () | IObject (InlineObj _ _ _ (ObjMath m)) <- toList (parInlines x1), not (maDisplay m) ] == 1
           && length [ () | IObject (InlineObj _ _ _ (ObjMath m)) <- toList (parInlines x2), maDisplay m ] == 1)
      check "objects: the simplified tight wrap is noted"
        (any ("tight" `T.isInfixOf`) (map T.pack (dmNotes dm)))
    _ -> check "objects: three paragraphs" False
  -- A text box: its paragraphs are -1, refs and floats dropped, nesting bounded.
  let tb inner = T.concat
        [ "<w:r><w:drawing><wp:inline><wp:extent cx=\"914400\" cy=\"914400\"/><wp:docPr id=\"3\" name=\"t\"/>"
        , "<a:graphic><a:graphicData uri=\"http://schemas.microsoft.com/office/word/2010/wordprocessingShape\">"
        , "<wps:wsp><wps:spPr><a:prstGeom prst=\"rect\"/></wps:spPr><wps:txbx><w:txbxContent>", inner
        , "</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>" ]
      nestTb :: Int -> T.Text
      nestTb 0 = p "core"
      nestTb k = "<w:p>" <> tb (nestTb (k - 1)) <> "</w:p>"
      dmT = doc1 (nestTb 30)
  check "objects: text boxes nest boundedly and their paragraphs are not in the body"
    (bodyParOrds dmT == [0] && dmParCount dmT == 1 && forceDocModel dmT == ())
  check "objects: text-box paragraphs carry ordinal -1"
    (all (== (-1)) (boxOrds dmT) && not (null (boxOrds dmT)))
  where
    boxOrds dm = foldBlocks (Visit { vRun = \a _ _ -> a, vObj = \a o -> a ++ objOrds o }) [] (dmBlocks dm)
    objOrds o = case o of
      ObjDrawing d -> concatMap shOrds (drShapes d)
      _ -> []
    shOrds s = case shKind s of
      SkGeom _ _ (Just t) -> [ parOrd x | BPar x <- toList (tbBlocks t) ]
      SkGroup _ ss -> concatMap shOrds ss
      _ -> []

------------------------------------------------------------------------------
-- One object part, many references (Fable review #3, B1)

chartXml :: Int -> Int -> T.Text
chartXml nser npts = T.concat
  [ "<c:chartSpace xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\">"
  , "<c:chart><c:plotArea><c:lineChart><c:grouping val=\"standard\"/>"
  , T.concat [ T.concat [ "<c:ser><c:idx val=\"", tshow k, "\"/><c:order val=\"", tshow k, "\"/><c:val><c:numRef><c:numCache>"
                        , T.concat [ "<c:pt idx=\"" <> tshow i <> "\"><c:v>" <> tshow (i `mod` 97) <> "</c:v></c:pt>" | i <- [0 .. npts - 1] ]
                        , "</c:numCache></c:numRef></c:val></c:ser>" ] | k <- [0 .. nser - 1] ]
  , "<c:axId val=\"1\"/><c:axId val=\"2\"/></c:lineChart>"
  , "<c:catAx><c:axId val=\"1\"/><c:crossAx val=\"2\"/></c:catAx><c:valAx><c:axId val=\"2\"/><c:crossAx val=\"1\"/></c:valAx>"
  , "</c:plotArea></c:chart></c:chartSpace>" ]
  where tshow = T.pack . show

chartRefXml :: T.Text -> T.Text
chartRefXml rid = T.concat
  [ "<w:r><w:drawing><wp:inline><wp:extent cx=\"914400\" cy=\"914400\"/><wp:docPr id=\"1\" name=\"c\"/>"
  , "<a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/chart\">"
  , "<c:chart xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\" r:id=\"", rid, "\"/>"
  , "</a:graphicData></a:graphic></wp:inline></w:drawing></w:r>" ]

objectBudgetTests :: (String -> Bool -> IO ()) -> IO ()
objectBudgetTests check = do
  let objs dm = foldDoc (Visit { vRun = \a _ _ -> a, vObj = \a o -> o : a }) [] dm
      charts dm = [ ir | ObjChart ir <- objs dm ]
      holders dm = [ l | ObjPlaceholder l <- objs dm ]
      pkgWith xml n = mkPkg [("word/charts/chart1.xml", xml)] [rel "ch" "chart" "charts/chart1.xml"]
                           (T.concat (replicate n ("<w:p>" <> chartRefXml "ch" <> "</w:p>")))
      dmS = parseDocx (pkgWith (chartXml 2 5) 50)
  check "budget: fifty references to one chart part are fifty charts"
    (length (charts dmS) == 50 && null (holders dmS))
  shared <- case charts dmS of
    (a : rest) -> and <$> mapM (sameObj a) rest
    [] -> pure False
  check "budget: every reference shares one parsed chart" shared
  -- 2 series x 10 000 points: 20 002 points a reference, so 1 000 000 admit 49.
  let dmB = parseDocx (pkgWith (chartXml 2 10000) 120)
  check "budget: references past the chart-point budget are placeholders, with a note"
    (length (charts dmB) == maxDocChartPoints `div` 20002 && length (holders dmB) == 120 - length (charts dmB)
       && any ("chart points" `T.isInfixOf`) (map T.pack (dmNotes dmB)))
  let pad = T.replicate (maxObjectPartBytes `div` 10 + 1) "<!-- x -->"
      dmH = parseDocx (pkgWith (chartXml 1 3 <> pad) 3)
  check "budget: a chart part larger than maxObjectPartBytes is a placeholder without being parsed"
    (null (charts dmH) && length (holders dmH) == 3)
  -- SmartArt: the cached drawing behind one data part, placed many times.
  let dsp = T.concat
        [ "<dsp:drawing xmlns:dsp=\"http://schemas.microsoft.com/office/drawing/2008/diagram\""
        , " xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><dsp:spTree>"
        , "<dsp:nvGrpSpPr><dsp:cNvPr id=\"0\" name=\"\"/><dsp:cNvGrpSpPr/></dsp:nvGrpSpPr><dsp:grpSpPr/>"
        , "<dsp:sp modelId=\"{1}\"><dsp:nvSpPr><dsp:cNvPr id=\"1\" name=\"\"/><dsp:cNvSpPr/></dsp:nvSpPr>"
        , "<dsp:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"914400\" cy=\"457200\"/></a:xfrm>"
        , "<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val=\"4472C4\"/></a:solidFill></dsp:spPr></dsp:sp>"
        , "</dsp:spTree></dsp:drawing>" ]
      dataXml = T.concat
        [ "<dgm:dataModel xmlns:dgm=\"http://schemas.openxmlformats.org/drawingml/2006/diagram\""
        , " xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\""
        , " xmlns:dsp=\"http://schemas.microsoft.com/office/drawing/2008/diagram\">"
        , "<dgm:ptLst/><dgm:extLst><a:ext uri=\"http://schemas.microsoft.com/office/drawing/2008/diagram\">"
        , "<dsp:dataModelExt relId=\"dr\" minVer=\"http://schemas.openxmlformats.org/drawingml/2006/diagram\"/></a:ext></dgm:extLst></dgm:dataModel>" ]
      smartRef = T.concat
        [ "<w:p><w:r><w:drawing><wp:inline><wp:extent cx=\"914400\" cy=\"457200\"/><wp:docPr id=\"2\" name=\"s\"/>"
        , "<a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/diagram\">"
        , "<dgm:relIds xmlns:dgm=\"http://schemas.openxmlformats.org/drawingml/2006/diagram\" r:dm=\"dm\" r:lo=\"lo\" r:qs=\"qs\" r:cs=\"cs\"/>"
        , "</a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>" ]
      dmA = parseDocx (mkPkg [("word/diagrams/data1.xml", dataXml), ("word/diagrams/drawing1.xml", dsp)]
                             [ rel "dm" "diagramData" "diagrams/data1.xml"
                             , rel "dr" "diagramDrawing" "diagrams/drawing1.xml" ]
                             (T.concat (replicate 30 smartRef)))
      drawings = [ d | ObjDrawing d <- objs dmA ]
  check "budget: thirty placements of one SmartArt are thirty drawings" (length drawings == 30)
  sharedA <- case drawings of
    (a : rest) -> and <$> mapM (sameObj a) rest
    [] -> pure False
  check "budget: every placement of one SmartArt shares one parsed drawing" sharedA

------------------------------------------------------------------------------
-- The canonical ordinal

ordinalTests :: (String -> Bool -> IO ()) -> IO ()
ordinalTests check = do
  let alt req inner fb = T.concat
        [ "<mc:AlternateContent><mc:Choice Requires=\"", req, "\">", inner, "</mc:Choice>"
        , "<mc:Fallback>", fb, "</mc:Fallback></mc:AlternateContent>" ]
      bodyU = T.concat [ p "a", alt "zz" (p "choice1" <> p "choice2") (p "fb1" <> p "fb2" <> p "fb3"), p "b" ]
      pkgU = mkPkg [] [] bodyU
      dmU = parseDocx pkgU
      evs = maybe [] nsEventsBytes (pkgRead pkgU "word/document.xml")
  -- The unselected choice's two paragraphs still take ordinals 1 and 2, so
  -- the fallback's paragraphs repeat 2, the last one issued before them.
  check "ordinal: an unsupported body-level Choice selects the Fallback, whose paragraphs repeat the ordinal"
    (map parText (pars dmU) == ["a", "fb1", "fb2", "fb3", "b"] && bodyParOrds dmU == [0, 2, 2, 2, 3]
       && dmParCount dmU == 4 && canonicalParCount evs == 4)
  let bodyS = T.concat [ p "a", alt "wps" (p "c1" <> "<w:tbl><w:tr><w:tc>" <> p "c2" <> "</w:tc></w:tr></w:tbl>") (p "f"), p "b" ]
      pkgS = mkPkg [] [] bodyS
      dmS = parseDocx pkgS
  check "ordinal: a supported Choice is read with ordinals of its own"
    (map blockText (toList (dmBlocks dmS)) == ["a", "c1", "c2", "b"] && bodyParOrds dmS == [0, 1, 2, 3]
       && dmParCount dmS == canonicalParCount (maybe [] nsEventsBytes (pkgRead pkgS "word/document.xml")))
  let bodyW = T.concat [ "<w:sdt><w:sdtPr/><w:sdtContent>", p "in sdt", "<w:customXml>", p "in custom", "</w:customXml>"
                       , "</w:sdtContent></w:sdt>", "<w:del>", p "deleted par", "</w:del>", p "end" ]
      dmW = doc1 bodyW
  check "ordinal: body-level content controls and custom XML are streamed into"
    (map parText (pars dmW) == ["in sdt", "in custom", "end"] && bodyParOrds dmW == [0, 1, 2])
  -- The reflow mapping records ordinals the model has.
  let tbl = "<w:tbl><w:tr><w:tc>" <> p "" <> p "c1" <> "</w:tc><w:tc>" <> p "c2" <> "</w:tc></w:tr></w:tbl>"
      bodyR = T.concat [ p "first", p "", tbl, p "last" ]
      pkgR = mkPkg [] [] bodyR
      dmR = parseDocx pkgR
      docBytes = maybe BS.empty id (pkgRead pkgR "word/document.xml")
      (rp, rmap, _) = docxParsIndexed docBytes
  check "ordinal: docxParsIndexed records the canonical ordinals (a row maps to its first paragraph)"
    (IM.toList rmap == [(0, 0), (1, 2), (2, 5)] && Seq.length rp == 3
       && all (`elem` bodyParOrds dmR) (IM.elems rmap) && fst (docxPars docBytes) == rp)

------------------------------------------------------------------------------
-- Settings, fonts, background, totality

miscTests :: (String -> Bool -> IO ()) -> IO ()
miscTests check = do
  let set = T.concat
        [ "<w:settings", nsDecl, "><w:defaultTabStop w:val=\"360\"/><w:evenAndOddHeaders/><w:displayBackgroundShape/>"
        , "<w:footnotePr><w:numFmt w:val=\"chicago\"/><w:numRestart w:val=\"eachPage\"/></w:footnotePr>"
        , "<w:endnotePr><w:pos w:val=\"sectEnd\"/></w:endnotePr>"
        , "<w:compat><w:splitPgBreakAndParaMark/><w:ulTrailSpace/><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"x\" w:val=\"14\"/></w:compat>"
        , "<m:mathPr><m:mathFont m:val=\"STIX Two Math\"/></m:mathPr></w:settings>" ]
      ft = T.concat
        [ "<w:fonts", nsDecl, "><w:font w:name=\"Calibri\"><w:altName w:val=\"Carlito, Body\"/><w:charset w:val=\"00\"/>"
        , "<w:family w:val=\"swiss\"/><w:pitch w:val=\"variable\"/>"
        , "<w:embedRegular r:id=\"f1\" w:fontKey=\"{12345678-9ABC-DEF0-1122-334455667788}\"/>"
        , "<w:embedBold r:id=\"fx\" w:fontKey=\"{12345678-9ABC-DEF0-1122-334455667788}\"/></w:font>"
        , "<w:font w:name=\"Symbol\"><w:charset w:val=\"02\"/><w:family w:val=\"roman\"/></w:font></w:fonts>" ]
      ftRels = rels [ rel "f1" "font" "fonts/font1.odttf"
                    , "<Relationship Id=\"fx\" Type=\"x/font\" Target=\"http://x/f.odttf\" TargetMode=\"External\"/>" ]
      docbg = "<w:document" <> nsDecl <> "><w:background w:color=\"FFFF00\"/><w:body>"
      base = mkPkg [ ("word/settings.xml", set), ("word/fontTable.xml", ft), ("word/_rels/fontTable.xml.rels", ftRels) ] [] (p "x")
      members = pkgMembers base ++ ["word/fonts/font1.odttf"]
      readM n = case n of
        "word/document.xml" -> fmap (BS.append (TE.encodeUtf8 docbg) . BS.drop (BS.length (TE.encodeUtf8 ("<w:document" <> nsDecl <> "><w:body>")))) (pkgRead base n)
        _ -> pkgRead base n
      dm = parseDocx (Package members readM)
      s = dmSettings dm
  check "settings: tab stop, even/odd, compat flags and mode"
    (setDefaultTab s == twipsT 360 && setEvenAndOdd s && setSplitPgBreakAndParaMark s && setUlTrailSpace s
       && setCompatMode s == 14 && not (setNoColumnBalance s))
  check "settings: document-wide note properties"
    (dmFootnotePr dm == NoteProps NpPageBottom NfChicago 1 NrEachPage && npPos (dmEndnotePr dm) == NpSectEnd)
  check "settings: the background is read when displayBackgroundShape is set"
    (fmap (`near` (255, 255, 0)) (dmBackground dm) == Just True)
  check "fonts: the font table describes each font"
    (dmFonts dm == [ FontInfo "Calibri" ["Carlito", "Body"] FgSwiss FpVariable False
                   , FontInfo "Symbol" [] FgRoman FpDefault True ])
  check "fonts: embedded fonts by canonical member, external ones dropped"
    (dmEmbedded dm == [EmbeddedFont "Calibri" False False "word/fonts/font1.odttf" "{12345678-9ABC-DEF0-1122-334455667788}"])
  check "model: dmEstBytes is positive and deterministic"
    (dmEstBytes dm > 0 && dmEstBytes (parseDocx (Package members readM)) == dmEstBytes dm)
  check "model: an empty package gives an empty document and a note"
    (let e = parseDocx emptyPackage in null (bodyParOrds e) && not (null (dmNotes e)) && Seq.length (dmSections e) == 1)
  check "model: a body that is not XML gives an empty document"
    (let e = parseDocx (Package ["word/document.xml"] (\n -> if n == "word/document.xml" then Just "\0\1\2garbage<<<" else Nothing))
     in forceDocModel e == () && Seq.length (dmSections e) == 1)
  check "model: the default run comes from docDefaults and the default style"
    (rpSizeHp (dmDefaultRun (withStyles "<w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val=\"24\"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"N\"><w:rPr><w:b/></w:rPr></w:style>" (p "x"))) == 24)

------------------------------------------------------------------------------
-- Reading a real package (what the driver does, minus the IO budget split)

-- | Read a @.docx@ the way the driver does: list the archive, read
-- 'docxPartsToRead' in order under the per-member and package caps.
loadDocx :: FilePath -> IO (Either String Package)
loadDocx path = do
  r <- try (BS.readFile path) :: IO (Either SomeException BS.ByteString)
  case r of
    Left e -> pure (Left (show e))
    Right bs -> pure (pkgFromBytes bs)

pkgFromBytes :: BS.ByteString -> Either String Package
pkgFromBytes bs = do
  let size = BS.length bs
      tailN = min size Z.eocdSearchBytes
  ec <- Z.findEocd (BS.drop (size - tailN) bs) (toInteger (size - tailN))
  let cd = BS.take (fromInteger (Z.ecCdSize ec)) (BS.drop (fromInteger (Z.ecCdOff ec)) bs)
  entries <- Z.parseCentral (Z.ecPrefix ec) cd
  let names = map Z.zeName entries
      member e = do
        let off = fromInteger (Z.zeOffset e)
        doff <- Z.localDataOffset (BS.take Z.localHeaderBytes (BS.drop off bs))
        Z.memberBytes e (BS.take (fromInteger (Z.zePacked e)) (BS.drop (off + doff) bs))
      byName = M.fromList [ (Z.zeName e, e) | e <- reverse entries ]
      readAll _ [] acc = acc
      readAll total (n : ns) acc = case M.lookup n byName of
        Nothing -> readAll total ns acc
        Just e -> case member e of
          Right b | total + BS.length b <= maxDocXmlBytes -> readAll (total + BS.length b) ns (M.insert n b acc)
                  | otherwise -> acc
          Left _ -> readAll total ns acc
      got = readAll 0 (docxPartsToRead names) M.empty
  Right (Package names (`M.lookup` got))

-- | Everything wrong with a model against "Cmedit.DocModel"'s invariants
-- (empty for a valid one).
modelProblems :: DocModel -> [String]
modelProblems dm =
  let secs = toList (dmSections dm)
      nb = Seq.length (dmBlocks dm)
      contiguous = and (zipWith (\a b -> secStart a + secCount a == secStart b) secs (drop 1 secs))
      covers = case (secs, reverse secs) of
        (s0 : _, sl : _) -> secStart s0 == 0 && secStart sl + secCount sl == nb && (secCount sl > 0 || nb == 0)
        _ -> False
      sane = all (\s -> sanitizeSect (secProps s) == secProps s) secs
      hfIds = [ i | s <- secs, let r = spHdrFtr (secProps s)
                  , Just i <- [hfHdrDefault r, hfHdrFirst r, hfHdrEven r, hfFtrDefault r, hfFtrFirst r, hfFtrEven r] ]
      ords = bodyParOrds dm
      nonDec = and (zipWith (<=) ords (drop 1 ords))
      startsZero = null ords || head ords == 0
      countOK = null ords || maximum ords < dmParCount dm
      bodyRefs = foldBlocks refVisit [] (dmBlocks dm)
      storyRefs = concatMap (foldBlocks refVisit [] . snd) (IM.toList (dmHdrFtrs dm) ++ IM.toList (dmFootnotes dm) ++ IM.toList (dmEndnotes dm))
      footOK = all (\(f, i) -> if f then IM.member i (dmFootnotes dm) else IM.member i (dmEndnotes dm)) bodyRefs
      stories = dmBlocks dm : IM.elems (dmHdrFtrs dm) ++ IM.elems (dmFootnotes dm) ++ IM.elems (dmEndnotes dm)
      storyNonBody = IM.elems (dmHdrFtrs dm) ++ IM.elems (dmFootnotes dm) ++ IM.elems (dmEndnotes dm)
      blocksAll = concatMap (concatMap allBlocks . toList) stories
      parsAll = [ x | BPar x <- blocksAll ]
      tablesAll = [ t | BTable t <- blocksAll ]
      runOK x = all (\i -> case i of
                        IRun _ t -> not (T.null t) && T.length t <= maxRunChars
                        _ -> True) (toList (parInlines x))
      anchorsOK x = sort [ i | IAnchor i <- toList (parInlines x) ] == [0 .. Seq.length (parFloats x) - 1]
      fontsOK x = all (\rp -> let RunFonts a h e c _ = rpFonts rp in not (any T.null [a, h, e, c]))
                      (parMark x : [ rp | IRun rp _ <- toList (parInlines x) ])
      tableOK t =
        let g = length (tblGrid t)
            rows = toList (tblRows t)
            nrows = length rows
        in g >= 1 && g <= maxTableCols && nrows >= 1 && all (>= 0) (tblGrid t)
           && and [ not (Seq.null (rowCells r)) | r <- rows ]
           && and [ cellGridCol c >= rowGridBefore r && cellGridCol c + cellGridSpan c <= g && cellGridSpan c >= 1
                    && (cellRowSpan c == 0 || not (Seq.null (cellBlocks c)))
                    && (cellRowSpan c /= 0 || Seq.null (cellBlocks c))
                    && ri + max 1 (cellRowSpan c) <= nrows
                  | (ri, r) <- zip [0 ..] rows, c <- toList (rowCells r) ]
           && and [ and (zipWith (\a b -> cellGridCol a + cellGridSpan a <= cellGridCol b) cs (drop 1 cs))
                  | r <- rows, let cs = toList (rowCells r) ]
           && headerLeading (map rowHeader rows)
      headerLeading hs = not (or (dropWhile id hs))
      nonBodyOrds = [ parOrd x | s <- storyNonBody, b <- toList s, BPar x <- allBlocks b ]
  in [ "sections not contiguous" | not contiguous ] ++ [ "sections do not cover the body" | not covers ]
     ++ [ "unsanitised section" | not sane ] ++ [ "dangling header id" | not (all (`IM.member` dmHdrFtrs dm) hfIds) ]
     ++ [ "ordinals decrease" | not nonDec ] ++ [ "ordinals do not start at 0" | not startsZero ]
     ++ [ "dmParCount too small" | not countOK ] ++ [ "dangling note reference" | not footOK ]
     ++ [ "note reference outside the body" | not (null storyRefs) ]
     ++ [ "bad run" | not (all runOK parsAll) ] ++ [ "bad anchors" | not (all anchorsOK parsAll) ]
     ++ [ "empty font slot" | not (all fontsOK parsAll) ] ++ [ "bad table" | not (all tableOK tablesAll) ]
     ++ [ "table nesting" | maxDepth (dmBlocks dm) > maxTableNestDepth ]
     ++ [ "non-body ordinal" | not (all (== (-1)) nonBodyOrds) ]
     ++ [ "too many blocks" | length blocksAll > maxDocBlocks + 1 ]
     ++ [ "not forced" | forceDocModel dm /= () ]
  where
    refVisit = Visit { vRun = \a _ _ -> a, vObj = \a _ -> a }
    allBlocks b = b : case b of
      BPar _ -> []
      BTable t -> [ b'' | r <- toList (tblRows t), c <- toList (rowCells r), b' <- toList (cellBlocks c), b'' <- allBlocks b' ]

-- Note references in a story (foldBlocks reports runs and objects, not
-- reference inlines, so walk the blocks).
refsIn :: Seq.Seq Block -> [(Bool, Int)]
refsIn = concatMap blk . toList
  where
    blk b = case b of
      BPar x -> concatMap inl (toList (parInlines x))
      BTable t -> concat [ refsIn (cellBlocks c) | r <- toList (tblRows t), c <- toList (rowCells r) ]
    inl i = case i of
      IFootnoteRef _ n _ -> [(True, n)]
      IEndnoteRef _ n _ _ -> [(False, n)]
      _ -> []

------------------------------------------------------------------------------
-- Corpus

-- Plain text of the body for the parity check, with the normalisation of
-- contracts §3.15: everything that is not a letter or digit in a run
-- of the body dropped (whitespace, the reflow view's bullets, soft hyphens,
-- symbol-font private-use characters), the rest compared in order.
normText :: T.Text -> T.Text
normText = T.filter keep
  where
    keep c = not (isSpace c) && c /= '\x2022' && c /= '\x00AD' && not (c >= '\xE000' && c <= '\xF8FF')

modelText :: DocModel -> T.Text
modelText dm = T.concat (map go (toList (dmBlocks dm)))
  where
    go b = case b of
      BPar x -> parText x <> "\n"
      BTable t -> T.concat [ T.intercalate "\t" [ T.concat (map go (toList (cellBlocks c))) | c <- toList (rowCells r) ] <> "\n"
                           | r <- toList (tblRows t) ]

-- The reflow side: the body with its equations taken out (the reflow view
-- prints an equation's characters; the model holds it as an object).
reflowText :: BS.ByteString -> T.Text
reflowText bs =
  let (ps, _) = docxPars (stripMath bs)
  in T.unlines [ T.concat (map rrText (rpRuns x)) | x <- toList ps ]

stripMath :: BS.ByteString -> BS.ByteString
stripMath = go
  where
    go b = case BS.breakSubstring "<m:oMath" b of
      (pre, rest)
        | BS.null rest -> pre
        | otherwise ->
            let isPara = "<m:oMathPara" `BS.isPrefixOf` rest
                close = if isPara then "</m:oMathPara>" else "</m:oMath>"
                selfClose = BS.takeWhile (/= 62) rest
            in if "/" `BS.isSuffixOf` selfClose
                 then pre <> go (BS.drop (BS.length selfClose + 1) rest)
                 else case BS.breakSubstring close rest of
                        (_, r2) | BS.null r2 -> pre
                                | otherwise -> pre <> go (BS.drop (BS.length close) r2)

corpusDir :: IO FilePath
corpusDir = do
  h <- getHomeDirectory
  pure (h ++ "/.cache/cmedit-work/p43/docx")

listDocx :: FilePath -> IO [FilePath]
listDocx d = do
  ok <- doesDirectoryExist d
  if not ok then pure [] else do
    fs <- listDirectory d
    pure [ d ++ "/" ++ f | f <- sort fs, ".docx" `isSuffixOf` f ]

-- Pointer equality of two values once both are evaluated.
sameObj :: a -> a -> IO Bool
sameObj a b = do
  x <- evaluate a
  y <- evaluate b
  pure (ptrEq x y)

-- Parse with a deadline, catching everything: Left the failure.
parseTimed :: Int -> Package -> IO (Either String (DocModel, Double))
parseTimed us pkg = do
  t0 <- getCurrentTime
  r <- try (timeout us (evaluate (let dm = parseDocx pkg in forceDocModel dm `seq` dm)))
  t1 <- getCurrentTime
  let secs = realToFrac (diffUTCTime t1 t0) :: Double
  pure $ case r of
    Left e -> Left ("exception: " ++ show (e :: SomeException))
    Right Nothing -> Left "timeout"
    Right (Just dm) -> Right (dm, secs)

corpusTests :: (String -> Bool -> IO ()) -> IO ()
corpusTests check = do
  dir <- corpusDir
  fixtures <- listDocx (dir ++ "/fixtures")
  if null fixtures then putStrLn "  (docxparse: corpus not found, corpus tests skipped)" else do
    results <- forM fixtures $ \f -> do
      ep <- loadDocx f
      case ep of
        Left e -> pure (f, Left ("load: " ++ e))
        Right pkg -> do
          r <- parseTimed 20000000 pkg
          pure (f, fmap (\(dm, _) -> (pkg, dm)) r)
    let bad = [ (f, e) | (f, Left e) <- results ]
        good = [ (f, pkg, dm) | (f, Right (pkg, dm)) <- results ]
        name f = reverse (takeWhile (/= '/') (reverse f))
    unless (null bad) (mapM_ (\(f, e) -> putStrLn ("    " ++ name f ++ ": " ++ e)) bad)
    check "corpus: every synthetic fixture parses" (null bad)
    let probs = [ (name f, ps) | (f, _, dm) <- good, let ps = modelProblems dm ++ [ "note ref invalid" | not (refsOK dm) ], not (null ps) ]
    unless (null probs) (mapM_ (\(f, ps) -> putStrLn ("    " ++ f ++ ": " ++ show ps)) probs)
    check "corpus: every model satisfies the DocModel invariants" (null probs)
    let ordBad = [ name f | (f, pkg, dm) <- good
                          , let body = docxBodyPart pkg >>= pkgRead pkg
                          , Just b <- [body]
                          , let (_, m, _) = docxParsIndexed b
                          , dmParCount dm /= canonicalParCount (nsEventsBytes b)
                            || not (all (`IS.member` IS.fromList (bodyParOrds dm)) (IM.elems m)) ]
    unless (null ordBad) (putStrLn ("    ordinal mismatch: " ++ show ordBad))
    check "corpus: dmParCount is canonicalParCount and every reflow ordinal is in the model" (null ordBad)
    let parity = [ (name f, a, b) | (f, pkg, dm) <- good
                                  , Just b0 <- [docxBodyPart pkg >>= pkgRead pkg]
                                  , let a = normText (modelText dm); b = normText (reflowText b0), a /= b ]
    forM_ parity $ \(f, a, b) ->
      let common = length (takeWhile id (zipWith (==) (T.unpack a) (T.unpack b)))
      in putStrLn ("    parity " ++ f ++ " differs at " ++ show common ++ ": model "
                   ++ show (T.take 60 (T.drop common a)) ++ " / reflow " ++ show (T.take 60 (T.drop common b)))
    check "corpus: body text agrees with the reflow mapping (contracts 3.15 normalisation)" (null parity)
    let has n f = case [ dm | (fp, _, dm) <- good, name fp == n ] of
          (dm : _) -> f dm
          [] -> True
        objs dm = foldDoc (Visit { vRun = \a _ _ -> a, vObj = \a o -> o : a }) [] dm
    check "corpus: features reach the model in the fixtures that exercise them"
      (and [ has "t1_numbering_formats.docx" (\dm -> length [ () | x <- pars dm, isJust (parList x) ] >= 7)
           , has "t1_table_spans_borders.docx" (\dm -> any (> 1) [ cellRowSpan c | BTable t <- toList (dmBlocks dm), r <- toList (tblRows t), c <- toList (rowCells r) ])
           , has "t1_headers_footers.docx" (\dm -> IM.size (dmHdrFtrs dm) >= 3)
           , has "t2_footnotes_endnotes.docx" (\dm -> not (IM.null (dmFootnotes dm)) && not (IM.null (dmEndnotes dm)))
           , has "t1_inline_images.docx" (\dm -> length [ () | ObjImage _ <- objs dm ] >= 2)
           , has "t25_chart_bar.docx" (\dm -> not (null [ () | ObjChart _ <- objs dm ]))
           , has "t25_math_omml.docx" (\dm -> length [ () | ObjMath _ <- objs dm ] >= 3)
           , has "t2_float_square.docx" (\dm -> any (not . Seq.null . parFloats) (pars dm))
           , has "t1_sections_pages.docx" (\dm -> Seq.length (dmSections dm) >= 3)
           , has "t1_fields_page.docx" (\dm -> not (null [ () | s <- IM.elems (dmHdrFtrs dm), BPar x <- toList s, IField {} <- toList (parInlines x) ]))
           , has "t1_styles_theme.docx" (\dm -> any (\x -> any (rpBold . fst) (runsOf x)) (pars dm)) ])
  -- Hostile files: under a second each (at the test suite's -O0, a
  -- generous multiple), no exception, no picture outside the package.
  hostile <- listDocx (dir ++ "/hostile")
  unless (null hostile) $ do
    hs <- forM hostile $ \f -> do
      ep <- loadDocx f
      case ep of
        Left _ -> pure (f, Right 0)
        Right pkg -> do
          r <- parseTimed 10000000 pkg
          pure (f, case r of
                     Left e -> Left e
                     Right (dm, t) | not (imagesInside pkg dm) -> Left "picture outside the package"
                                   | not (null (modelProblems dm)) -> Left (show (modelProblems dm))
                                   | otherwise -> Right t)
    let failures = [ (f, e) | (f, Left e) <- hs ]
        slow = [ (f, t) | (f, Right t) <- hs, t > 5 ]
    mapM_ (\(f, e) -> putStrLn ("    hostile " ++ f ++ ": " ++ e)) failures
    check "hostile: every file parses with no exception and a valid model" (null failures)
    check "hostile: every file parses in bounded time" (null slow)
  -- The fuzz corpus and in-test truncations and bit flips.
  fuzz <- listDocx (dir ++ "/fuzz")
  unless (null fuzz) $ do
    fs <- forM fuzz $ \f -> do
      ep <- loadDocx f
      case ep of
        Left _ -> pure Nothing
        Right pkg -> do
          r <- parseTimed 10000000 pkg
          pure (case r of
                  Left e -> Just (f, e)
                  Right (dm, _) | not (null (modelProblems dm)) -> Just (f, show (modelProblems dm))
                                | otherwise -> Nothing)
    let fails = [ x | Just x <- fs ]
    mapM_ (\(f, e) -> putStrLn ("    fuzz " ++ f ++ ": " ++ e)) fails
    check "fuzz: every mutated file parses to a valid model" (null fails)
  let sample = take 3 [ f | f <- fixtures, any (`isSuffixOf` f) ["t1_table_spans_borders.docx", "t2_footnotes_endnotes.docx", "t1_numbering_multilevel.docx"] ]
  unless (null sample) $ do
    rs <- forM sample $ \f -> do
      ep <- loadDocx f
      case ep of
        Left _ -> pure []
        Right pkg -> forM (mutations pkg) $ \pk -> do
          r <- parseTimed 5000000 pk
          pure (either Just (\(dm, _) -> if null (modelProblems dm) then Nothing else Just (show (modelProblems dm))) r)
    let fails = [ e | Just e <- concat rs ]
    mapM_ (\e -> putStrLn ("    mutation: " ++ e)) (take 5 fails)
    check "fuzz: truncations and bit flips of every part parse to valid models" (null fails)
  where
    refsOK dm = all (\(f, i) -> if f then IM.member i (dmFootnotes dm) else IM.member i (dmEndnotes dm)) (refsIn (dmBlocks dm))
                && all (null . refsIn) (IM.elems (dmHdrFtrs dm) ++ IM.elems (dmFootnotes dm) ++ IM.elems (dmEndnotes dm))
    imagesInside pkg dm =
      let ms = pkgMembers pkg
          refs = foldDoc (Visit { vRun = \a _ _ -> a, vObj = \a o -> objectImages o ++ a }) [] dm
      in all (\r -> (T.null (imPart r) || imPart r `elem` ms) && maybe True (`elem` ms) (imSvgPart r)) refs

-- Truncations and bit flips of each XML part of a package.
mutations :: Package -> [Package]
mutations pkg =
  [ pkg { pkgRead = \n -> if n == part then Just b' else pkgRead pkg n }
  | part <- docxPartsToRead (pkgMembers pkg), Just b <- [pkgRead pkg part], BS.length b > 0
  , b' <- [ BS.take k b | k <- cuts (BS.length b) ] ++ [ flipAt k b | k <- cuts (BS.length b) ] ]
  where
    cuts n = nubSmall [ n * i `div` 7 | i <- [1 .. 6 :: Int] ]
    nubSmall = foldr (\x acc -> if x `elem` acc then acc else x : acc) []
    flipAt k b = let (x, y) = BS.splitAt k b
                 in case BS.uncons y of
                      Just (c, r) -> x <> BS.cons (c `xor` 0x5a) r
                      Nothing -> b
