{-# LANGUAGE OverloadedStrings #-}
-- | Tests for "Cmedit.XmlNs", the namespace-resolved XML layer of the
-- graphical DOCX page view (plan 0043 §4.2), and for the totality of the
-- object parsers' placeholder bodies that are typed in terms of it.
--
-- Spec.hs calls 'xmlNsSpec' with its own @check@.
module XmlNsSpec (xmlNsSpec) where

import qualified Data.ByteString as BS
import Data.Maybe (isJust, isNothing)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE

import Cmedit.Chart (ChartParseEnv(..), parseChart)
import Cmedit.DocModel (defaultRunProps, defaultTheme, inchesT, twipsT, ptsT)
import Cmedit.DocxDraw (nullDrawParseEnv, parseDrawing, parsePicture, parseVml)
import Cmedit.DocxParse (canonicalParCount, canonicalSkipped)
import Cmedit.MathLayout (MathParseEnv(..), parseMath)
import Cmedit.Scene (Color(..))
import Cmedit.XmlNs

xmlNsSpec :: (String -> Bool -> IO ()) -> IO ()
xmlNsSpec check = do
  nsTests check
  treeTests check
  altTests check
  boundTests check
  valueTests check
  handOffTests check

wT, wS, aT, aS :: T.Text
wT = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
wS = "http://purl.oclc.org/ooxml/wordprocessingml/main"
aT = "http://schemas.openxmlformats.org/drawingml/2006/main"
aS = "http://purl.oclc.org/ooxml/drawingml/main"

mcU, wpsU :: T.Text
mcU = "http://schemas.openxmlformats.org/markup-compatibility/2006"
wpsU = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape"

root :: T.Text -> Element
root t = case parseTreeText t of
  Just (e, _) -> e
  Nothing -> Element (QName NsNone "none") [] emptyScope []

-- Names of an element and its descendants, depth first.
names :: Element -> [QName]
names e = elName e : concatMap names (childElems e)

-- An element and all its descendants.
allOf :: Element -> [Element]
allOf e = e : concatMap allOf (childElems e)

-- Is a stream well nested, and how deep does it go?
nesting :: [NsEvent] -> (Bool, Int)
nesting = go 0 0
  where
    go :: Int -> Int -> [NsEvent] -> (Bool, Int)
    go d mx [] = (d == 0, mx)
    go d mx (e : r) = case e of
      NsStart _ _ _ -> go (d + 1) (max mx (d + 1)) r
      NsEnd -> if d <= 0 then (False, mx) else go (d - 1) mx r
      NsText _ -> if d <= 0 then (False, mx) else go d mx r

------------------------------------------------------------------------------

nsTests :: (String -> Bool -> IO ()) -> IO ()
nsTests check = do
  let pairs =
        [ (wT, wS, NsW), (aT, aS, NsA)
        , ("http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing", "http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing", NsWp)
        , ("http://schemas.openxmlformats.org/drawingml/2006/picture", "http://purl.oclc.org/ooxml/drawingml/picture", NsPic)
        , ("http://schemas.openxmlformats.org/drawingml/2006/chart", "http://purl.oclc.org/ooxml/drawingml/chart", NsC)
        , ("http://schemas.openxmlformats.org/drawingml/2006/diagram", "http://purl.oclc.org/ooxml/drawingml/diagram", NsDgm)
        , ("http://schemas.openxmlformats.org/officeDocument/2006/math", "http://purl.oclc.org/ooxml/officeDocument/math", NsM)
        , ("http://schemas.openxmlformats.org/officeDocument/2006/relationships", "http://purl.oclc.org/ooxml/officeDocument/relationships", NsR)
        , ("http://schemas.openxmlformats.org/officeDocument/2006/extended-properties", "http://purl.oclc.org/ooxml/officeDocument/extendedProperties", NsEp) ]
  check "xmlns: Transitional and Strict URIs map to the same namespace"
    (all (\(t, s, ns) -> uriNs t == ns && uriNs s == ns) pairs)
  check "xmlns: the single-family namespaces"
    (uriNs mcU == NsMc && uriNs wpsU == NsWps
       && uriNs "http://schemas.microsoft.com/office/word/2010/wordprocessingGroup" == NsWpg
       && uriNs "http://schemas.microsoft.com/office/word/2010/wordprocessingCanvas" == NsWpc
       && uriNs "http://schemas.microsoft.com/office/drawing/2008/diagram" == NsDsp
       && uriNs "http://schemas.microsoft.com/office/drawing/2016/SVG/main" == NsAsvg
       && uriNs "urn:schemas-microsoft-com:vml" == NsV
       && uriNs "urn:schemas-microsoft-com:office:office" == NsO
       && uriNs "urn:schemas-microsoft-com:office:word" == NsW10
       && uriNs "http://schemas.openxmlformats.org/package/2006/relationships" == NsRel
       && uriNs "http://schemas.openxmlformats.org/package/2006/content-types" == NsCt
       && uriNs "http://schemas.openxmlformats.org/package/2006/metadata/core-properties" == NsCp
       && uriNs "http://purl.org/dc/elements/1.1/" == NsDc
       && uriNs "http://schemas.openxmlformats.org/drawingml/2006/lockedCanvas" == NsLc
       && uriNs "http://purl.oclc.org/ooxml/drawingml/lockedCanvas" == NsLc)
  check "xmlns: an unknown URI is NsOther, the empty one NsNone, space is ignored"
    (uriNs "http://example.com/x" == NsOther && uriNs "" == NsNone && uriNs "  " == NsNone
       && uriNs (T.concat [" ", wT, "\n"]) == NsW
       && uriNs (T.toUpper wT) == NsOther)
  check "xmlns: no two listed namespaces share a constructor by accident"
    (uriNs wT /= uriNs aT && uriNs "urn:schemas-microsoft-com:vml" /= uriNs "urn:schemas-microsoft-com:office:office")

  -- The prefix is irrelevant: only the URI it is bound to counts.
  let odd = root (T.concat ["<ns0:document xmlns:ns0='", wS, "' xmlns:d='", aT, "'><ns0:body><d:p/></ns0:body></ns0:document>"])
  check "xmlns: elements resolve by URI whatever the prefix"
    (names odd == [QName NsW "document", QName NsW "body", QName NsA "p"])
  let rebind = root (T.concat
        [ "<x:a xmlns:x='", wT, "'><x:b xmlns:x='", aT, "'><x:c/></x:b><x:d/></x:a>" ])
  check "xmlns: a prefix rebound in a nested scope reverts outside it"
    (names rebind == [QName NsW "a", QName NsA "b", QName NsA "c", QName NsW "d"])
  let dflt = root (T.concat
        [ "<document xmlns='", wT, "'><body><p xmlns='", aT, "'><r/></p><q xmlns=''><s/></q><t/></body></document>" ])
  check "xmlns: the default namespace applies to unprefixed elements, and can be changed or removed"
    (names dflt == [ QName NsW "document", QName NsW "body", QName NsA "p", QName NsA "r"
                   , QName NsNone "q", QName NsNone "s", QName NsW "t" ])
  let attrs = root (T.concat
        [ "<w:p xmlns:w='", wT, "' xmlns='", wT, "' w:val='1' val='2' xml:space='preserve' zz:q='3'/>" ])
  check "xmlns: an unprefixed attribute is in no namespace, even under a default namespace"
    (attr NsNone "val" attrs == Just "2" && attr NsW "val" attrs == Just "1")
  check "xmlns: xml: is always bound; an undeclared prefix is NsOther"
    (attr NsXml "space" attrs == Just "preserve" && attr NsOther "q" attrs == Just "3")
  check "xmlns: namespace declarations are not attributes"
    (length (elAttrs attrs) == 4)
  check "xmlns: an element with an undeclared prefix, and one with no namespace at all"
    (names (root "<zz:a><b/></zz:a>") == [QName NsOther "a", QName NsNone "b"])
  check "xmlns: resolvePrefix sees the scope of the element asked"
    (let inner = head (childElems rebind)
     in resolvePrefix (elScope rebind) "x" == NsW && resolvePrefix (elScope inner) "x" == NsA
        && resolvePrefix (elScope inner) "nope" == NsOther && resolvePrefix emptyScope "" == NsNone
        && resolvePrefix emptyScope "xml" == NsXml && resolvePrefix (elScope dflt) "" == NsW)

------------------------------------------------------------------------------

treeTests :: (String -> Bool -> IO ()) -> IO ()
treeTests check = do
  let doc = root (T.concat
        [ "<?xml version='1.0'?>\n<w:document xmlns:w='", wT, "' xmlns:r='"
        , "http://schemas.openxmlformats.org/officeDocument/2006/relationships'>\n"
        , "  <w:body>\n    <w:p>\n      <w:pPr><w:jc w:val='center'/><w:keepNext/><w:b w:val='0'/></w:pPr>\n"
        , "      <w:r><w:t xml:space='preserve'> </w:t></w:r>\n"
        , "      <w:r><w:t>a &amp; b</w:t><w:drawing r:id='rId7'/></w:r>\n"
        , "    </w:p>\n  </w:body>\n</w:document>" ])
      p = descend [(NsW, "body"), (NsW, "p")] doc
      pPr = p >>= child NsW "pPr"
  check "xmlns: indentation between elements is dropped, text-only content is kept exactly"
    (fmap (length . elKids) (child NsW "body" doc) == Just 1
       && fmap (map textOf . children NsW "r") p == Just [" ", "a & b"])
  check "xmlns: child, children, descend, childVal"
    (isJust p && fmap (length . children NsW "r") p == Just 2
       && (pPr >>= childVal NsW "jc") == Just "center"
       && isNothing (descend [(NsW, "body"), (NsA, "p")] doc)
       && isNothing (pPr >>= childVal NsW "ind"))
  check "xmlns: toggle children: absent, bare, and switched off"
    ((pPr >>= onOffChild NsW "keepNext") == Just True && (pPr >>= onOffChild NsW "b") == Just False
       && (pPr >>= onOffChild NsW "i") == Nothing)
  check "xmlns: attr reaches another vocabulary's attribute; ownAttr does not"
    (let dr = p >>= descendFirst "drawing"
     in (dr >>= attr NsR "id") == Just "rId7" && (dr >>= ownAttr "id") == Nothing)
  check "xmlns: ownAttr accepts the element's namespace or none"
    (let e = root (T.concat ["<c:gapWidth xmlns:c='http://schemas.openxmlformats.org/drawingml/2006/chart' val='150'/>"])
         f = root (T.concat ["<w:jc xmlns:w='", wT, "' w:val='both'/>"])
     in valOf e == Just "150" && valOf f == Just "both" && elIs NsC "gapWidth" e && elNs f == NsW && elLocal f == "jc")
  check "xmlns: textOf gathers nested text in order"
    (fmap textOf p == Just " a & b")

  -- Streaming: one subtree at a time, the rest of the stream in step.
  let evs = nsEvents (T.concat ["<w:body xmlns:w='", wT, "'><w:p><w:r/></w:p><w:tbl/><w:p>x</w:p></w:body>"])
      inner = drop 1 evs
  check "xmlns: takeElement takes one subtree and returns the rest"
    (case takeElement defaultSupportedNs 100 inner of
       Just (e1, False, r1) -> elIs NsW "p" e1 && case takeElement defaultSupportedNs 100 r1 of
         Just (e2, False, r2) -> elIs NsW "tbl" e2 && case takeElement defaultSupportedNs 100 r2 of
           Just (e3, False, r3) -> textOf e3 == "x" && r3 == [NsEnd]
           _ -> False
         _ -> False
       _ -> False)
  check "xmlns: takeElement wants an element at the head"
    (isNothing (takeElement defaultSupportedNs 100 []) && isNothing (takeElement defaultSupportedNs 100 [NsEnd]) && isNothing (takeElement defaultSupportedNs 100 [NsText "x"]))
  check "xmlns: skipElement drops exactly one subtree"
    (fmap (\(e, _, _) -> elLocal e) (takeElement defaultSupportedNs 100 (skipElement inner)) == Just "tbl"
       && skipElement [NsEnd] == [NsEnd] && null (skipElement []))
  check "xmlns: parseTree reads bytes, with or without a BOM, and nothing from nothing"
    (let bytes = TE.encodeUtf8 (T.concat ["<w:a xmlns:w='", wT, "'/>"])
     in fmap (elName . fst) (parseTree bytes) == Just (QName NsW "a")
        && fmap (elName . fst) (parseTree (BS.append (BS.pack [0xEF, 0xBB, 0xBF]) bytes)) == Just (QName NsW "a")
        && isNothing (parseTree BS.empty) && isNothing (parseTreeText "just text") && isNothing (parseTreeText "<!-- c -->"))
  check "xmlns: equal local names of one parse are equal QNames"
    (let e = root "<a><b/><b/></a>" in case childElems e of
       [x, y] -> elName x == elName y
       _ -> False)
  where
    descendFirst l e = case [ c | c <- allElems e, elLocal c == l ] of
      (c : _) -> Just c
      [] -> Nothing
    allElems e = e : concatMap allElems (childElems e)

------------------------------------------------------------------------------

altTests :: (String -> Bool -> IO ()) -> IO ()
altTests check = do
  let hdr extra = T.concat ["<mc:AlternateContent xmlns:mc='", mcU, "' xmlns:wps='", wpsU, "' xmlns:unk='http://example.com/new' ", extra, ">"]
      alt body = root (T.concat [hdr "", body, "</mc:AlternateContent>"])
      sel = map elLocal . childElems
      choice req inner = T.concat ["<mc:Choice Requires='", req, "'>", inner, "</mc:Choice>"]
      fallback inner = T.concat ["<mc:Fallback>", inner, "</mc:Fallback>"]
  check "xmlns: AlternateContent takes a Choice whose namespaces are all supported"
    (sel (alt (T.concat [choice "wps" "<new/>", fallback "<old/>"])) == ["new"])
  check "xmlns: AlternateContent falls back when a required namespace is unknown"
    (sel (alt (T.concat [choice "unk" "<new/>", fallback "<old/>"])) == ["old"]
       && sel (alt (T.concat [choice "wps unk" "<new/>", fallback "<old/>"])) == ["old"])
  check "xmlns: AlternateContent falls back when a required prefix is not declared"
    (sel (alt (T.concat [choice "wps nowhere" "<new/>", fallback "<old/>"])) == ["old"])
  check "xmlns: AlternateContent takes the first acceptable Choice, never two branches"
    (sel (alt (T.concat [choice "unk" "<a/>", choice "wps" "<b/>", choice "wps" "<c/>", fallback "<old/>"])) == ["b"])
  check "xmlns: a Choice with no Requires, or an empty one, is never taken"
    (sel (alt (T.concat ["<mc:Choice><new/></mc:Choice>", fallback "<old/>"])) == ["old"]
       && sel (alt (T.concat [choice "  " "<new/>", fallback "<old/>"])) == ["old"])
  check "xmlns: no acceptable Choice and no Fallback selects nothing"
    (null (sel (alt (choice "unk" "<new/>"))) && null (sel (alt "")))
  check "xmlns: Requires is resolved in the Choice's own scope"
    (sel (alt (T.concat [ "<mc:Choice Requires='p' xmlns:p='", wpsU, "'><new/></mc:Choice>", fallback "<old/>" ])) == ["new"]
       && sel (alt (T.concat [ "<mc:Choice Requires='wps' xmlns:wps='http://example.com/other'><new/></mc:Choice>", fallback "<old/>" ])) == ["old"])
  check "xmlns: selectAlternate on a hand-built element (the body parser's use)"
    (let sc = elScope (alt "")
         leaf l = Element (QName NsNone l) [] sc []
         ch req l = Element (QName NsMc "Choice") [(QName NsNone "Requires", req)] sc [NElem (leaf l)]
         fb = Element (QName NsMc "Fallback") [] sc [NElem (leaf "old")]
         ac kids = Element (QName NsMc "AlternateContent") [] sc (map NElem kids)
         pick sup e = [ elLocal c | NElem c <- selectAlternate sup e ]
     in pick defaultSupportedNs (ac [ch "wps" "new", fb]) == ["new"]
        && pick defaultSupportedNs (ac [ch "unk" "new", fb]) == ["old"]
        && pick (const False) (ac [ch "wps" "new", fb]) == ["old"]
        && pick (const True) (ac [ch "unk" "a", ch "wps" "b", fb]) == ["a"]
        && null (pick defaultSupportedNs (ac [ch "unk" "new"])))
  check "xmlns: the drawing canvas is not supported by default, so its fallback is used"
    (not (defaultSupportedNs NsWpc) && defaultSupportedNs NsWps && defaultSupportedNs NsWpg
       && not (defaultSupportedNs NsOther) && not (defaultSupportedNs NsNone))
  let run = root (T.concat
        [ "<r xmlns:mc='", mcU, "' xmlns:wps='", wpsU, "'><a/>"
        , "<mc:AlternateContent>", choice "wps" (T.concat ["<mc:AlternateContent>", choice "zz" "<deep/>", fallback "<b/><c/>", "</mc:AlternateContent>"])
        , fallback "<old/>", "</mc:AlternateContent><d/></r>" ])
  check "xmlns: a tree never contains an AlternateContent: the selected branch is spliced in place, nested ones included"
    (map elLocal (childElems run) == ["a", "b", "c", "d"]
       && all ((/= QName NsMc "AlternateContent") . elName) (allOf run))
  let boxed = root (T.concat
        [ "<p xmlns:mc='", mcU, "' xmlns:wps='", wpsU, "'><mc:AlternateContent>"
        , choice "wps" "<t>box</t>", fallback "<t>box</t>", "</mc:AlternateContent></p>" ])
  check "xmlns: the plain helpers see one branch, not a shape and its fallback"
    (textOf boxed == "box" && length (children NsNone "t" boxed) == 1 && isJust (child NsNone "t" boxed))
  check "xmlns: an AlternateContent taken as the root keeps its name and holds only the selected branch"
    (let e = alt (T.concat [choice "wps" "<new/>", fallback "<old/>"])
     in elIs NsMc "AlternateContent" e && map elLocal (childElems e) == ["new"])
  check "xmlns: the predicate given to takeElement decides the branch"
    (let evs = nsEvents (T.concat
           [ "<p xmlns:mc='", mcU, "' xmlns:wps='", wpsU, "'><mc:AlternateContent>"
           , choice "wps" "<new/>", fallback "<old/>", "</mc:AlternateContent></p>" ])
         pick sup = fmap (\(e, _, _) -> map elLocal (childElems e)) (takeElement sup 100 evs)
     in pick (const True) == Just ["new"] && pick (const False) == Just ["old"])
  check "xmlns: a Choice requiring the Word 2010 drawing extensions falls back"
    (not (defaultSupportedNs NsWp14)
       && map elLocal (childElems (root (T.concat
            [ "<p xmlns:mc='", mcU, "' xmlns:wp14='http://schemas.microsoft.com/office/word/2010/wordprocessingDrawing'>"
            , "<mc:AlternateContent>", choice "wp14" "<pct/>", fallback "<off/>", "</mc:AlternateContent></p>" ]))) == ["off"])

------------------------------------------------------------------------------

boundTests :: (String -> Bool -> IO ()) -> IO ()
boundTests check = do
  let deep = T.concat [T.replicate 5000 "<a>", "x", T.replicate 5000 "</a>"]
      (okDeep, depthDeep) = nesting (nsEvents deep)
  check "xmlns: hostile nesting gives a well-nested stream no deeper than the cap"
    (okDeep && depthDeep <= maxNsDepth && depthDeep > 100)
  check "xmlns: hostile nesting builds a bounded tree"
    (case parseTreeText deep of
       Just (e, _) -> depthOf e <= maxNsDepth
       Nothing -> False)
  let wide = T.concat ["<r>", T.replicate 1000 "<c>t</c>", "</r><after/>"]
  check "xmlns: a node budget cuts the tree, says so, and keeps the stream in step"
    (case takeElement defaultSupportedNs 10 (nsEvents wide) of
       Just (e, cut, rest) -> cut && countNodes e <= 10 && countNodes e >= 5
                              && fmap (\(a, _, _) -> elLocal a) (takeElement defaultSupportedNs 10 rest) == Just "after"
       Nothing -> False)
  check "xmlns: a budget that is not reached does not report a cut"
    (case takeElement defaultSupportedNs 5000 (nsEvents wide) of
       Just (e, cut, _) -> not cut && countNodes e == 2001
       Nothing -> False)
  check "xmlns: a budget of zero or less still returns the element itself"
    (case takeElement defaultSupportedNs 0 (nsEvents wide) of
       Just (e, cut, _) -> cut && elLocal e == "r" && null (elKids e)
       Nothing -> False)
  let manyNs = T.concat
        [ "<a ", T.concat [ T.concat ["xmlns:p", T.pack (show i), "='", wT, "' "] | i <- [1 .. 1000 :: Int] ], "><p1:x/><p1000:y/></a>" ]
  check "xmlns: bindings in scope are capped; later prefixes resolve to NsOther"
    (let e = root manyNs
     in length (scopeBindings (elScope e)) == maxNsBindings && maxNsBindings == 64
        && map elName (childElems e) == [QName NsW "x", QName NsOther "y"])
  check "xmlns: a prefix re-declared past the cap keeps its outer binding"
    (let t = T.concat
           [ "<a xmlns:q='", wT, "' ", T.concat [ T.concat ["xmlns:p", T.pack (show i), "='", wT, "' "] | i <- [1 .. 100 :: Int] ]
           , "><b xmlns:q='", aT, "'><q:x/></b></a>" ]
     in map elName (concatMap childElems (childElems (root t))) == [QName NsW "x"])
  let manyAttrs = T.concat ["<a ", T.concat [ T.concat ["k", T.pack (show i), "='v' "] | i <- [1 .. 5000 :: Int] ], "/><b/>"]
  check "xmlns: attributes per element are capped, in the stream and in the tree"
    (case nsEvents manyAttrs of
       (NsStart _ as _ : _) -> length as == maxNsAttrs
       _ -> False)
  check "xmlns: attributes are charged to the node budget"
    (case takeElement defaultSupportedNs 10 (nsEvents "<r a='1' b='2' c='3' d='4' e='5' f='6' g='7' h='8'><c/><c/><c/></r>") of
       Just (e, cut, _) -> cut && length (childElems e) == 1
       Nothing -> False)
  check "xmlns: stray closing tags and unclosed elements still nest"
    (fst (nesting (nsEvents "</x></y><a><b></a></zz></q>text<c>")) && fst (nesting (nsEvents "<a><b><c>")))
  check "xmlns: text outside the root is dropped"
    (nsEvents "lead<a>in</a>trail" == [NsStart (QName NsNone "a") [] emptyScope, NsText "in", NsEnd])

  -- Truncation at every offset, as text and as bytes: always well nested,
  -- always a total tree.
  let sample = T.concat
        [ "<?xml version=\"1.0\" encoding=\"UTF-8\"?><w:document xmlns:w=\"", wT, "\" xmlns:mc=\"", mcU
        , "\" xmlns:wps=\"", wpsU, "\"><w:body><w:p w:rsidR=\"00AB\"><w:r><w:t xml:space=\"preserve\">caf\xe9 &amp; \x4e2d</w:t>"
        , "<mc:AlternateContent><mc:Choice Requires=\"wps\"><wps:wsp/></mc:Choice><mc:Fallback><w:pict/></mc:Fallback>"
        , "</mc:AlternateContent></w:r></w:p><!-- c --><![CDATA[x]]></w:body></w:document>" ]
      total t = let evs = nsEvents t
                    tree = parseTreeText t
                in fst (nesting evs) && length (show tree) >= 0
                   && maybe True (\(e, _) -> length (concatMap childElems (allOf e)) >= 0) tree
  check "xmlns: every truncation of a sample is well nested and builds a tree"
    (all (\n -> total (T.take n sample)) [0 .. T.length sample])
  let bytes = TE.encodeUtf8 sample
  check "xmlns: every truncation of the sample's bytes parses without an exception"
    (all (\n -> let b = BS.take n bytes
                in fst (nesting (nsEventsBytes b)) && length (show (parseTree b)) >= 0)
         [0 .. BS.length bytes])
  check "xmlns: the untruncated sample reads as written"
    (case parseTreeText sample of
       Just (e, False) -> names e == [ QName NsW "document", QName NsW "body", QName NsW "p", QName NsW "r"
                                     , QName NsW "t", QName NsWps "wsp" ]
       _ -> False)
  where
    depthOf :: Element -> Int
    depthOf e = 1 + maximum (0 : map depthOf (childElems e))
    countNodes :: Element -> Int
    countNodes e = 1 + sum [ case k of { NElem c -> countNodes c; NText _ -> 1 } | k <- elKids e ]

------------------------------------------------------------------------------

valueTests :: (String -> Bool -> IO ()) -> IO ()
valueTests check = do
  check "xmlns: readInt"
    (readInt "42" == Just 42 && readInt " -7 " == Just (-7) && readInt "+3" == Just 3
       && readInt "" == Nothing && readInt "1.5" == Nothing && readInt "12a" == Nothing && readInt "-" == Nothing)
  check "xmlns: readInt saturates at every length, with no sign flip near the word size"
    (all (\n -> readInt (T.replicate n "9") == Just (if n <= 18 then read (replicate n '9') else 1000000000000000000)
                 && readInt (T.cons '-' (T.replicate n "9")) == Just (negate (if n <= 18 then read (replicate n '9') else 1000000000000000000)))
         [1 .. 30]
       && readInt "1000000000000000001" == Just 1000000000000000000
       && readInt "999999999999999999" == Just 999999999999999999)
  check "xmlns: readInt saturates instead of overflowing"
    (readInt (T.replicate 40 "9") == Just 1000000000000000000
       && readInt (T.cons '-' (T.replicate 40 "9")) == Just (-1000000000000000000))
  check "xmlns: readDouble"
    (readDouble "1.5" == Just 1.5 && readDouble "-.25" == Just (-0.25) && readDouble "3" == Just 3
       && readDouble "1e3" == Just 1000 && readDouble "2.5E-1" == Just 0.25
       && readDouble "" == Nothing && readDouble "." == Nothing && readDouble "abc" == Nothing
       && readDouble "1.5pt" == Nothing && readDouble "NaN" == Nothing && readDouble "INF" == Nothing)
  check "xmlns: readDouble never yields a non-finite number"
    (all (maybe True (\d -> not (isNaN d) && not (isInfinite d)))
         [ readDouble "1e999999", readDouble "-1e400", readDouble (T.replicate 500 "9")
         , readDouble (T.append "0." (T.replicate 500 "9")), readDouble "1e-999999" ])
  check "xmlns: readOnOff"
    (readOnOff Nothing && readOnOff (Just "1") && readOnOff (Just "true") && readOnOff (Just "on")
       && not (readOnOff (Just "0")) && not (readOnOff (Just "false")) && not (readOnOff (Just " OFF ")))
  check "xmlns: readHexColor"
    (readHexColor "FF0000" == Just (Color 1 0 0 1) && readHexColor "#000000" == Just (Color 0 0 0 1)
       && readHexColor "auto" == Nothing && readHexColor "FFF" == Nothing && readHexColor "GG0000" == Nothing)
  check "xmlns: lengths in their own units"
    (readTwips "1440" == Just (inchesT 1) && readTwips "-20" == Just (-1280)
       && readHalfPts "24" == Just (ptsT 12) && readEighthPts "8" == Just (ptsT 1)
       && readEmu "914400" == Just (inchesT 1) && readEmu "12700" == Just (ptsT 1))
  check "xmlns: universal measures"
    (readUniversal "1in" == Just (inchesT 1) && readUniversal "72pt" == Just (inchesT 1)
       && readUniversal "2.54cm" == Just (inchesT 1) && readUniversal "25.4mm" == Just (inchesT 1)
       && readUniversal "6pc" == Just (inchesT 1) && readUniversal " 12 pt " == Just (ptsT 12)
       && readUniversal "12" == Nothing && readUniversal "12furlongs" == Nothing && readUniversal "pt" == Nothing)
  check "xmlns: a unit-measure attribute accepts a universal measure or a fraction"
    (readTwips "1in" == Just (inchesT 1) && readEmu "1in" == Just (inchesT 1)
       && readHalfPts "12pt" == Just (ptsT 12) && readTwips "720.5" == Just (twipsT 720 + 32)
       && readTwips "wide" == Nothing && readEmu "" == Nothing)
  check "xmlns: lengths clamp absurd values instead of overflowing"
    (all (maybe False (\v -> abs v <= 1099511627776))
         [ readTwips (T.replicate 30 "9"), readEmu (T.replicate 30 "9"), readHalfPts (T.cons '-' (T.replicate 30 "9"))
         , readUniversal "1e300in", readEighthPts (T.replicate 30 "9") ])
  check "xmlns: percentages, Transitional and Strict"
    (readPct100k "50000" == Just 50000 && readPct100k "50%" == Just 50000 && readPct100k "-12.5%" == Just (-12500)
       && readPct100k "%" == Nothing && readPct100k "half" == Nothing)
  check "xmlns: table-width percentages, Transitional and Strict"
    (readPct50 "2500" == Just 2500 && readPct50 "50%" == Just 2500 && readPct50 "100%" == Just 5000
       && readPct50 "wide" == Nothing)

------------------------------------------------------------------------------

handOffTests :: (String -> Bool -> IO ()) -> IO ()
handOffTests check = do
  let el = root "<anything><at all='1'/></anything>"
      cenv = ChartParseEnv defaultTheme defaultRunProps noRels
      menv = MathParseEnv defaultRunProps "Cambria Math" (\rp _ -> rp)
  -- The canonical <w:p> ordinal (plan 4.3), pinned on a hand-built body.
  let body inner = nsEvents (T.concat
        [ "<w:document xmlns:w='", wT, "' xmlns:mc='", mcU, "' xmlns:wps='", wpsU, "' xmlns:a='", aT, "'>"
        , "<w:p>outside the body</w:p><w:body>", inner, "</w:body><w:p>after the body</w:p></w:document>" ])
      para = "<w:p><w:r><w:t>x</w:t></w:r></w:p>"
      table = T.concat ["<w:tbl><w:tr><w:tc>", para, para, "</w:tc><w:tc>", para, "</w:tc></w:tr></w:tbl>"]
      textbox = T.concat ["<w:p><w:r><w:drawing><wps:txbx><w:txbxContent>", para, para, "</w:txbxContent></wps:txbx><a:p/></w:drawing></w:r></w:p>"]
      alternate = T.concat
        [ "<mc:AlternateContent><mc:Choice Requires='wps'>", para, para, "</mc:Choice>"
        , "<mc:Fallback>", para, para, para, "</mc:Fallback></mc:AlternateContent>" ]
  check "ordinal: body paragraphs count, in order; nothing outside the body does"
    (canonicalParCount (body (T.concat [para, para, para])) == 3 && canonicalParCount (body "") == 0
       && canonicalParCount (nsEvents para) == 0)
  check "ordinal: paragraphs in table cells count"
    (canonicalParCount (body (T.concat [para, table, para])) == 5)
  check "ordinal: text-box paragraphs and DrawingML paragraphs do not count; their anchor paragraph does"
    (canonicalParCount (body (T.concat [para, textbox, para])) == 3)
  check "ordinal: a Choice's paragraphs count whichever branch is selected; a Fallback's never do"
    (canonicalParCount (body (T.concat [para, alternate, para])) == 4)
  check "ordinal: sdt content counts, sdt properties and tracked deletions do not"
    (canonicalParCount (body (T.concat
       [ "<w:sdt><w:sdtPr><w:p/></w:sdtPr><w:sdtContent>", para, "</w:sdtContent></w:sdt>"
       , "<w:del>", para, "</w:del><w:customXml>", para, "</w:customXml>" ])) == 2)
  check "ordinal: the skip set is the reflow view's"
    (all canonicalSkipped [QName NsW "txbxContent", QName NsW "drawing", QName NsW "pict", QName NsW "object", QName NsMc "Fallback", QName NsW "del", QName NsW "moveFrom"]
       && not (any canonicalSkipped [QName NsW "p", QName NsW "tbl", QName NsW "sdtContent", QName NsMc "Choice", QName NsA "txbxContent"]))
  check "ordinal: total on every truncation of a body"
    (let t = T.concat [ "<w:document xmlns:w='", wT, "'><w:body>", para, table, textbox, "</w:body></w:document>" ]
     in all (\n -> canonicalParCount (nsEvents (T.take n t)) >= 0) [0 .. T.length t])
  check "xmlns: noRels resolves nothing"
    (noRels "rId1" == RelMissing && RelPart "word/media/a.png" "image" /= RelExternal "http://x")
  check "chart: the placeholder parseChart is total"
    (let (r, notes) = parseChart cenv el in isNothing r && not (null notes))
  check "math: the placeholder parseMath is total"
    (let (r, notes) = parseMath menv el in isNothing r && not (null notes))
  check "docxdraw: the placeholder parsers are total"
    (let (d, n1) = parseDrawing nullDrawParseEnv 100 100 el
         (v, n2) = parseVml nullDrawParseEnv el
     in isNothing d && isNothing v && not (null n1) && not (null n2)
        && isNothing (parsePicture nullDrawParseEnv el))
