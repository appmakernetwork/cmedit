{-# LANGUAGE OverloadedStrings #-}
-- | Tests for the graphical page view's typesetter and painter (plan 0043,
-- workstream C): "Cmedit.DocLayout", "Cmedit.DocLayoutTable",
-- "Cmedit.DocLayoutFloat" and "Cmedit.DocPaint".
--
-- Models are built by hand with the small builder below, and laid out with
-- the empty face table, where every character is exactly half an em wide
-- (5 pt at the default 10 pt) with 0.8 em above and 0.2 em below the
-- baseline: so a line of n characters is 5n pt, a single-spaced line is
-- 10 pt, and the geometry can be asserted exactly.
--
-- Spec.hs calls 'docLayoutSpec' with its own @check@.
module DocLayoutSpec (docLayoutSpec) where

import Control.Exception (evaluate)
import Data.Foldable (toList)
import GHC.Stats (GCDetails(..), RTSStats(..), getRTSStats, getRTSStatsEnabled)
import System.Mem (performMajorGC)
import qualified Data.IntMap.Strict as IM
import qualified Data.IntSet as IS
import Data.List (foldl', nub, sort, sortOn)
import Data.Maybe (isJust, isNothing)
import qualified Data.Sequence as Seq
import qualified Data.Text as T

import Cmedit.DocLayout
import Cmedit.DocLayoutFloat
import Cmedit.DocLayoutTable (columnWidths, measureTable)
import Cmedit.DocLayoutTypes
import Cmedit.DocModel
import Cmedit.DocPaint (paintPage)
import Cmedit.Geom (Rect(..))
import Cmedit.PageGlyph (PageGlyph(..))
import Cmedit.Scene (Cmd(..), Color(..), Scene(..), black)
import qualified Data.ByteString as BS
import qualified Data.Map.Strict as M
import System.Directory (doesFileExist)
import Cmedit.Font (parseFont)
import Cmedit.Scene (Glyph(..))
import Cmedit.TextShape (DocFace(..), FaceId(..), FaceTable(..), emptyFaceTable)

------------------------------------------------------------------------------
-- The builder

pt :: Int -> Twip64
pt = ptsT

rp0 :: RunProps
rp0 = defaultRunProps

run :: T.Text -> Inline
run = IRun rp0

-- A paragraph of inlines with properties.
parP :: ParProps -> [Inline] -> Block
parP pp is = BPar (Par pp 0 Nothing rp0 (Seq.fromList is) Seq.empty)

par :: [Inline] -> Block
par = parP defaultParProps

txt :: T.Text -> Block
txt t = par [run t]

-- Words of four letters: "w000 w001 …".
wordsN :: Int -> T.Text
wordsN n = T.unwords [ T.pack ('w' : pad (show k)) | k <- [0 .. n - 1] ]
  where pad s = replicate (3 - length s) '0' ++ s

-- A one-section document, ordinals assigned in order.
docOf :: SectProps -> [Block] -> DocModel
docOf sp bs =
  let (bs', n) = numberPars bs
  in emptyDocModel { dmBlocks = Seq.fromList bs', dmSections = Seq.singleton (Section 0 (length bs') sp Seq.empty)
                   , dmParCount = n }

-- Several sections.
docSects :: [(SectProps, [Block])] -> DocModel
docSects ss =
  let blocksAll = concatMap snd ss
      (bs', n) = numberPars blocksAll
      starts = scanl (+) 0 (map (length . snd) ss)
      secs = [ Section st (length b) sp Seq.empty | ((sp, b), st) <- zip ss starts ]
  in emptyDocModel { dmBlocks = Seq.fromList bs', dmSections = Seq.fromList secs, dmParCount = n }

numberPars :: [Block] -> ([Block], Int)
numberPars = numberFrom 0

numberFrom :: Int -> [Block] -> ([Block], Int)
numberFrom k0 = foldl' step ([], k0)
  where
    step (acc, k) b = case b of
      BPar p -> (acc ++ [BPar p { parOrd = k }], k + 1)
      BTable t ->
        let (rows, k') = foldl' rowStep ([], k) (toList (tblRows t))
        in (acc ++ [BTable t { tblRows = Seq.fromList rows }], k')
    rowStep (rs, k) r =
      let (cs, k') = foldl' cellStep ([], k) (toList (rowCells r)) in (rs ++ [r { rowCells = Seq.fromList cs }], k')
    cellStep (cs, k) c =
      let (bs, k') = numberFrom k (toList (cellBlocks c)) in (cs ++ [c { cellBlocks = Seq.fromList bs }], k')

sp0 :: SectProps
sp0 = defaultSectProps

envOf :: DocModel -> LayoutEnv
envOf = mkLayoutEnv emptyFaceTable

pages :: DocModel -> [PageLayout]
pages dm = let env = envOf dm in [ fst (layoutPage env dm ps) | ps <- pageStarts env dm ]

-- The only page (or a blank stand-in, so a wrong page count fails the
-- assertions instead of the pattern).
one :: [PageLayout] -> PageLayout
one ps = case ps of
  [p] -> p
  _ -> emptyPageLayout (initialPageStart emptyDocModel) 0 0

-- The body's lines on a page: (top, x of the first glyph, text), top to bottom.
bodyLines :: [Item] -> [(Twip64, Twip64, T.Text)]
bodyLines items =
  let runs = [ r | ItGlyphs r <- items ]
      tops = nub (sort (map prTop runs))
      lineOf t = let rs = sortOn prX [ r | r <- runs, prTop r == t ]
                     gl = sortOn fst [ (prX r + lgX g, lgSrc g) | r <- rs, g <- prGlyphs r ]
                 in (t, minimum (map prX rs), T.concat (map snd gl))
  in map lineOf tops

pageText :: PageLayout -> [T.Text]
pageText pl = [ t | (_, _, t) <- bodyLines (layBody pl) ]

-- The right end of each line's glyphs.
lineEnds :: [Item] -> [Twip64]
lineEnds items =
  let runs = [ r | ItGlyphs r <- items ]
      tops = nub (sort (map prTop runs))
  in [ maximum [ prX r + lgX g + lgAdv g | r <- runs, prTop r == t, g <- prGlyphs r, not (T.all (== ' ') (lgSrc g)) ] | t <- tops ]

framesOf :: [Item] -> [Frame]
framesOf items = concat [ fr : framesOf kids | ItFrame fr kids <- items ]

baselines :: [Item] -> [Twip64]
baselines items = nub (sort [ prBase r | ItGlyphs r <- items ])

------------------------------------------------------------------------------

docLayoutSpec :: (String -> Bool -> IO ()) -> IO ()
docLayoutSpec check = do
  lineTests check
  spacingTests check
  breakTests check
  keepTests check
  paginationTests check
  tableTests check
  noteTests check
  sectionTests check
  floatTests check
  paintTests check
  reviewTests check
  memoryTests check
  missingGlyphTests check
  fuzzTests check

------------------------------------------------------------------------------
-- Lines

lineTests :: (String -> Bool -> IO ()) -> IO ()
lineTests check = do
  -- 40 four-letter words: 18 fit in 468 pt (18 * 20 + 17 * 5 = 445), 19 do not (470).
  let dm = docOf sp0 [txt (wordsN 40)]
      pg = one (pages (dm))
      ls = bodyLines (layBody pg)
  check "doclayout: words wrap at the right margin, 18 per line"
    (map (\(_, _, t) -> length (T.words t)) ls == [18, 18, 4])
  check "doclayout: lines start at the left margin and keep their trailing space"
    (all (\(_, x, _) -> x == pt 72) ls
       && (\(_, _, t) -> T.isSuffixOf " " t) (head ls))
  check "doclayout: single lines are 10 pt apart and the first baseline is 8 pt below the top"
    (baselines (layBody pg) == [pt 80, pt 90, pt 100])
  check "doclayout: the body text reproduces the paragraph exactly"
    (T.concat (pageText pg) == wordsN 40)
  check "doclayout: lines share their band: prTop and prBottom per line"
    (and [ prBottom r - prTop r == pt 10 | ItGlyphs r <- layBody pg ])
  -- A word longer than the line is broken by character.
  let long = docOf sp0 [txt (T.replicate 100 "x")]
      lp = one (pages (long))
  check "doclayout: an overlong word breaks at the margin (93 characters of 5 pt)"
    (map T.length (pageText lp) == [93, 7])
  -- Alignment.
  let aligned al = head (pages (docOf sp0 [parP defaultParProps { ppAlign = al } [run (wordsN 40)]]))
      right = pt 540
  check "doclayout: right alignment ends every line at the margin"
    (all (== right) (lineEnds (layBody (aligned AlRight))))
  check "doclayout: centred lines are centred"
    (let pl = aligned AlCenter
         ls' = bodyLines (layBody pl)
         ends = lineEnds (layBody pl)
     in and [ abs ((x - pt 72) - (right - e)) <= 1 | ((_, x, _), e) <- zip ls' ends ])
  check "doclayout: justified lines reach the margin except the last"
    (let ends = lineEnds (layBody (aligned AlBoth)) in take 2 ends == [right, right] && ends !! 2 < right)
  check "doclayout: a justified line may shrink its spaces by up to a quarter to fit"
    (let j al = map (\(_, _, t) -> length (T.words t)) (bodyLines (layBody (one (pages (docOf sp0 [parP defaultParProps { ppAlign = al } [run (wordsN 19)]])))))
     in j AlBoth == [19] && j AlLeft == [18, 1]
        && lineEnds (layBody (one (pages (docOf sp0 [parP defaultParProps { ppAlign = AlBoth } [run (wordsN 19)]])))) == [right])
  check "doclayout: distributed lines reach the margin, the last included"
    (let ends = lineEnds (layBody (aligned AlDistribute)) in all (== right) ends)
  -- Indents.
  let ind = head (pages (docOf sp0 [parP defaultParProps { ppIndLeft = pt 72, ppIndFirst = pt 36 } [run (wordsN 40)]]))
  check "doclayout: left and first-line indents"
    (map (\(_, x, _) -> x) (bodyLines (layBody ind)) == [pt 180, pt 144, pt 144])
  let hang = head (pages (docOf sp0 [parP defaultParProps { ppIndLeft = pt 36, ppIndFirst = pt (-36) } [run (wordsN 40)]]))
  check "doclayout: a hanging indent starts the first line left of the rest"
    (map (\(_, x, _) -> x) (take 2 (bodyLines (layBody hang))) == [pt 72, pt 108])
  -- Tabs.
  let tabbed is pp = head (pages (docOf sp0 [parP pp is]))
      glyphX pl c = [ prX r + lgX g | ItGlyphs r <- layBody pl, g <- prGlyphs r, lgSrc g == T.singleton c ]
  check "doclayout: a default tab advances to the next half-inch stop"
    (glyphX (tabbed [run "ab", ITab rp0, run "c"] defaultParProps) 'c' == [pt 108])
  check "doclayout: a right tab ends its text at the stop"
    (let pl = tabbed [run "a", ITab rp0, run "xyz"] defaultParProps { ppTabs = [TabStop (pt 216) TabRight LeaderNone] }
     in glyphX pl 'z' == [pt 72 + pt 216 - pt 5])
  check "doclayout: a centre tab centres its text on the stop"
    (let pl = tabbed [run "a", ITab rp0, run "wxyz"] defaultParProps { ppTabs = [TabStop (pt 216) TabCenter LeaderNone] }
     in glyphX pl 'w' == [pt 72 + pt 216 - pt 10])
  check "doclayout: a decimal tab aligns the decimal point on the stop"
    (let pl = tabbed [run "a", ITab rp0, run "12.50"] defaultParProps { ppTabs = [TabStop (pt 216) TabDecimal LeaderNone] }
     in glyphX pl '.' == [pt 72 + pt 216])
  check "doclayout: a dot leader fills the tab's gap with untexted glyphs"
    (let pl = tabbed [run "a", ITab rp0, run "9"] defaultParProps { ppTabs = [TabStop (pt 216) TabRight LeaderDot] }
         leaders = [ r | ItGlyphs r <- layBody pl, all (T.null . lgSrc) (prGlyphs r), not (null (prGlyphs r)) ]
     in length leaders == 1 && length (prGlyphs (head leaders)) > 20)
  check "doclayout: a hanging indent is a tab stop for the first line"
    (glyphX (tabbed [run "1.", ITab rp0, run "z"] defaultParProps { ppIndLeft = pt 36, ppIndFirst = pt (-36) }) 'z' == [pt 108])
  -- List labels.
  let lbl = Just (ListLabel "1." rp0 SuffixTab AlLeft 0)
      listed = head (pages (docOf sp0 [BPar (Par defaultParProps { ppIndLeft = pt 36, ppIndFirst = pt (-36) } 0 lbl rp0 (Seq.fromList [run "item"]) Seq.empty)]))
  check "doclayout: a list label sits at the first-line position and its tab reaches the hanging indent"
    (glyphX listed '1' == [pt 72] && glyphX listed 'i' == [pt 108])
  check "doclayout: list label glyphs carry their text"
    (T.isPrefixOf "1." (head (pageText listed)))
  -- Fields.
  let fieldDoc = docOf sp0 { spPgNum = PgNum (Just 7) NfUpperRoman } [par [run "p", IField rp0 FldPage Nothing "1", IField rp0 FldNumPages Nothing "12"]]
      fp = head (pages fieldDoc)
  check "doclayout: PAGE is set as glyphs in the section's format"
    (head (pageText fp) == "pVII")
  check "doclayout: NUMPAGES is a placeholder with its width reserved from the cached text"
    (case [ f | ItField f <- layBody fp ] of
       [f] -> pfKind f == FldNumPages && pfW f == pt 10
       _ -> False)

------------------------------------------------------------------------------
-- Spacing and line rules

spacingTests :: (String -> Bool -> IO ()) -> IO ()
spacingTests check = do
  let two pp1 pp2 = head (pages (docOf sp0 [parP pp1 [run "one"], parP pp2 [run "two"]]))
      gap pl = case baselines (layBody pl) of
        [a, b] -> b - a
        _ -> -1
  check "doclayout: space after and space before collapse to the larger"
    (gap (two defaultParProps { ppSpaceAfter = pt 6 } defaultParProps { ppSpaceBefore = pt 4 }) == pt 16
       && gap (two defaultParProps { ppSpaceAfter = pt 2 } defaultParProps { ppSpaceBefore = pt 9 }) == pt 19)
  check "doclayout: contextual spacing drops the spacing between paragraphs of one style"
    (gap (two defaultParProps { ppSpaceAfter = pt 6, ppContextual = True } defaultParProps { ppSpaceBefore = pt 4, ppContextual = True }) == pt 10)
  check "doclayout: contextual spacing keeps the spacing between different styles"
    (gap (two defaultParProps { ppSpaceAfter = pt 6, ppContextual = True } defaultParProps { ppSpaceBefore = pt 4, ppContextual = True, ppStyle = 3 }) == pt 16)
  check "doclayout: space before applies at the top of the first page"
    (baselines (layBody (head (pages (docOf sp0 [parP defaultParProps { ppSpaceBefore = pt 12 } [run "x"]])))) == [pt 92])
  let ruled l = baselines (layBody (head (pages (docOf sp0 [parP defaultParProps { ppLine = l } [run (wordsN 40)]]))))
      pitches xs = zipWith (-) (drop 1 xs) xs
  check "doclayout: double line spacing doubles the pitch"
    (pitches (ruled (LineAuto 480)) == [pt 20, pt 20])
  check "doclayout: exact line spacing is exact"
    (pitches (ruled (LineExact (pt 14))) == [pt 14, pt 14])
  check "doclayout: at-least spacing never shrinks a line"
    (pitches (ruled (LineAtLeast (pt 4))) == [pt 10, pt 10] && pitches (ruled (LineAtLeast (pt 13))) == [pt 13, pt 13])
  check "doclayout: a one-unit exact line still advances by at least a point"
    (pitches (ruled (LineExact 1)) == [pt 1, pt 1])
  let gridded = docOf sp0 { spGrid = DocGrid GridLines (pt 18) } [txt (wordsN 40)]
  check "doclayout: lines snap to the document grid"
    (pitches (baselines (layBody (head (pages gridded)))) == [pt 18, pt 18])
  -- Borders and shading.
  let boxed = head (pages (docOf sp0 [parP defaultParProps { ppShade = Just black, ppBorders = noParBorders { pbdTop = Border BsSingle (pt 1) (pt 2) black } } [run "x"]]))
  check "doclayout: a top border pushes the text down by its space and width, and shading sits under it"
    (baselines (layBody boxed) == [pt 83]
       && case layBody boxed of
            (ItRect _ _ : _) -> True
            _ -> False
       && not (null [ () | ItRule _ <- layBody boxed ]))
  check "doclayout: automatic text over a dark shading is white"
    (all (\r -> prColor r == Color 1 1 1 1) [ r | ItGlyphs r <- layBody boxed ])

------------------------------------------------------------------------------
-- Explicit breaks

breakTests :: (String -> Bool -> IO ()) -> IO ()
breakTests check = do
  let dm = docOf sp0 [par [run "before", IBreak rp0 BrPage, run "after"], txt "next"]
      env = envOf dm
      sts = pageStarts env dm
  check "doclayout: a page break mid-paragraph ends the page and resumes after it"
    (length sts == 2 && psResume (sts !! 1) == BCPar 2 0 IS.empty && psBlock (sts !! 1) == 0)
  check "doclayout: the continuation is not a new paragraph and the next block follows"
    (map pageText (pages dm) == [["before"], ["after", "next"]])
  let dm2 = docOf sp0 [txt "one", par [run "two", IBreak rp0 BrPage], txt "three"]
  check "doclayout: a page break as a paragraph's last inline finishes it; the next page starts with the next block"
    (map pageText (pages dm2) == [["one", "two"], ["three"]]
       && psResume (pageStarts (envOf dm2) dm2 !! 1) == BCStart && psBlock (pageStarts (envOf dm2) dm2 !! 1) == 2)
  let dm3 = docOf sp0 [txt "one", par [IBreak rp0 BrPage, run "two"]]
  check "doclayout: a page break as a paragraph's first inline starts the page before it"
    (map pageText (pages dm3) == [["one"], ["two"]]
       && psResume (pageStarts (envOf dm3) dm3 !! 1) == BCPar 1 0 IS.empty)
  let dm4 = docOf sp0 [par [run "a", IBreak rp0 BrPage, IBreak rp0 BrPage, IBreak rp0 BrPage, run "b"]]
  check "doclayout: consecutive page breaks make empty pages, one break per page"
    (map pageText (pages dm4) == [["a"], [], [], ["b"]])
  let dm5 = docOf sp0 [txt "one", parP defaultParProps { ppPageBreakBefore = True } [run "two"]]
  check "doclayout: page break before starts a new page, and does nothing at a page top"
    (map pageText (pages dm5) == [["one"], ["two"]]
       && map pageText (pages (docOf sp0 [parP defaultParProps { ppPageBreakBefore = True } [run "two"]])) == [["two"]])
  let cols2 = sp0 { spCols = [Column (pt 216) (pt 36), Column (pt 216) 0] }
      dm6 = docOf cols2 [par [run "left", IBreak rp0 BrColumn, run "right"]]
      pg6 = one (pages (dm6))
      xs = [ (prX r, T.concat (map lgSrc (prGlyphs r))) | ItGlyphs r <- layBody pg6 ]
  check "doclayout: a column break moves to the next column on the same page"
    (sort xs == [(pt 72, "left"), (pt 324, "right")])
  check "doclayout: a column break in the last column is a page break"
    (length (pages (docOf sp0 [par [run "a", IBreak rp0 BrColumn, run "b"]])) == 2)
  let lb = docOf sp0 [par [run "a", IBreak rp0 (BrLine ClearNone), run "b"]]
  check "doclayout: a line break ends the line"
    (pageText (head (pages lb)) == ["a\x2028" `T.append` "", "b"] || map T.strip (pageText (head (pages lb))) == ["a", "b"])

------------------------------------------------------------------------------
-- Keep rules

keepTests :: (String -> Bool -> IO ()) -> IO ()
keepTests check = do
  -- The body is 648 pt: 64 lines of 10 pt (with 8 pt to spare).
  let filler n = [ txt "f" | _ <- [1 .. n :: Int] ]
      heading = parP defaultParProps { ppKeepNext = True } [run "Heading"]
      dm = docOf sp0 (filler 63 ++ [heading, txt (wordsN 40)])
  check "doclayout: keep-with-next moves a heading at the bottom of a page to the next"
    (case map pageText (pages dm) of
       (p1 : p2 : _) -> length p1 == 63 && take 1 p2 == ["Heading"]
       _ -> False)
  let dm2 = docOf sp0 (filler 61 ++ [txt (wordsN 60)])
  check "doclayout: widow control never leaves one line at the top of a page"
    (map (length . pageText) (pages dm2) == [63, 2])
  check "doclayout: a three-line paragraph that would leave a widow moves whole"
    (map (length . pageText) (pages (docOf sp0 (filler 62 ++ [txt (wordsN 40)]))) == [62, 3])
  let dm3 = docOf sp0 (filler 63 ++ [txt (wordsN 40)])
  check "doclayout: widow control never leaves one line at the bottom of a page (orphan)"
    (case map (length . pageText) (pages dm3) of
       [a, b] -> a == 63 && b == 3
       _ -> False)
  let noWidow = docOf sp0 (filler 62 ++ [parP defaultParProps { ppWidowControl = False } [run (wordsN 40)]])
  check "doclayout: without widow control the paragraph splits where it falls"
    (map (length . pageText) (pages noWidow) == [64, 1])
  let kl = docOf sp0 (filler 62 ++ [parP defaultParProps { ppKeepLines = True } [run (wordsN 40)]])
  check "doclayout: keep lines together moves the whole paragraph"
    (map (length . pageText) (pages kl) == [62, 3])
  let tall = docOf sp0 (filler 2 ++ [parP defaultParProps { ppKeepLines = True } [run (wordsN 1800)]])
  check "doclayout: a keep-lines paragraph taller than a page splits anyway"
    (let ps = pages tall in length ps >= 2 && length (pageText (head ps)) == 64)
  let chain = docOf sp0 [ parP defaultParProps { ppKeepNext = True } [run "k"] | _ <- [1 .. 200 :: Int] ]
  check "doclayout: a keep-with-next chain longer than a page breaks cleanly"
    (let ps = pages chain in length ps == 4 && sum (map (length . pageText) ps) == 200)

------------------------------------------------------------------------------
-- Pagination

paginationTests :: (String -> Bool -> IO ()) -> IO ()
paginationTests check = do
  let dm = docOf sp0 [ txt (wordsN (10 + k `mod` 50)) | k <- [0 .. 300 :: Int] ]
      env = envOf dm
      sts = pageStarts env dm
      pls = pages dm
  check "doclayout: a long document paginates and every checkpoint advances"
    (length sts > 5 && and (zipWith pageStartAdvances sts (drop 1 sts)))
  check "doclayout: the last page has no successor"
    (isNothing (snd (layoutPage env dm (last sts))))
  check "doclayout: every page's successor is the next checkpoint (one code path)"
    (and [ snd (layoutPage env dm a) == Just b | (a, b) <- zip sts (drop 1 sts) ])
  check "doclayout: resuming from any checkpoint reproduces the following pages"
    (and [ pageStartsFrom env dm (sts !! k) == drop k sts | k <- [0, 3, length sts - 1] ])
  check "doclayout: no text is lost or duplicated across pages"
    (T.unwords (concatMap (map T.strip . pageText) pls) == T.unwords [ wordsN (10 + k `mod` 50) | k <- [0 .. 300 :: Int] ])
  check "doclayout: no line leaves the body"
    (and [ prBottom r <= boxBottom (layBodyBox pl) + 1 | pl <- pls, ItGlyphs r <- layBody pl ])
  check "doclayout: page numbers count up and psParOrd never falls"
    (map psSectPage sts == [1 .. length sts] && and (zipWith (<=) (map psParOrd sts) (drop 1 (map psParOrd sts))))
  check "doclayout: layPage and laySectPage are the checkpoint's"
    (map layPage pls == map psPage sts && map laySectPage pls == map psSectPage sts)
  check "doclayout: the page cap stops the unfold"
    (length (pageStarts env { leCaps = defaultLayoutCaps { lcMaxPages = 3 } } dm) == 3)
  check "doclayout: the line cap still ends every page with progress"
    (let e = env { leCaps = defaultLayoutCaps { lcMaxLines = 5 } }
         s = pageStarts e dm
     in length s > length sts && and (zipWith pageStartAdvances s (drop 1 s)))
  check "doclayout: an empty document is one page"
    (length (pageStarts (envOf emptyDocModel) emptyDocModel) == 1)
  -- Headers and footers.
  let hdr = IM.fromList [ (1, Seq.fromList [txt "head", txt "head 2", txt "head 3", txt "head 4", txt "head 5", txt "head 6", txt "head 7", txt "head 8"])
                        , (2, Seq.fromList [par [run "page ", IField rp0 FldPage Nothing "1"]]) ]
      sph = sp0 { spHdrFtr = noHdrFtr { hfHdrDefault = Just 1, hfFtrDefault = Just 2 } }
      dh = (docOf sph [ txt (wordsN 20) | _ <- [1 .. 100 :: Int] ]) { dmHdrFtrs = hdr }
      envH = envOf dh
      plH = fst (layoutPage envH dh (initialPageStart dh))
  check "doclayout: header heights are memoised and a tall header pushes the body down"
    (hfHeights envH 0 HFDefault == HFHeights (pt 80) (pt 10)
       && bxY (layBodyBox plH) == pt 36 + pt 80)
  check "doclayout: the footer prints the page number"
    (let pls' = [ fst (layoutPage envH dh s) | s <- take 3 (pageStarts envH dh) ]
     in [ T.concat (map (\(_, _, t) -> t) (bodyLines (layFooter p))) | p <- pls' ] == ["page 1", "page 2", "page 3"])
  check "doclayout: header text sits at the header distance"
    (case bodyLines (layHeader plH) of
       ((t, _, _) : _) -> t == pt 36
       _ -> False)
  let shared = docSects [ (sph, [txt "x"]) | _ <- [1 .. 300 :: Int] ]
  check "doclayout: sections sharing one header share its measurement"
    (let e = envOf shared { dmHdrFtrs = hdr } in all (\s -> hfHeights e s HFDefault == HFHeights (pt 80) (pt 10)) [0, 150, 299])
  let hugeHdr = (docOf sph [txt "body"]) { dmHdrFtrs = IM.fromList [(1, Seq.fromList [ txt "h" | _ <- [1 .. 200 :: Int] ]), (2, Seq.empty)] }
  check "doclayout: the header reservation is clamped so the body keeps room"
    (let pl = fst (layoutPage (envOf hugeHdr) hugeHdr (initialPageStart hugeHdr))
     in bxH (layBodyBox pl) >= pt 36 && pageText pl == ["body"])

------------------------------------------------------------------------------
-- Tables

cellOf :: Int -> Int -> [Block] -> Cell
cellOf col span bs = Cell col span 1 TwAuto (CellMargins 0 (pt 5) 0 (pt 5)) allBorders Nothing VaTop TdLrTb False (Seq.fromList bs)

-- A cell with no borders (exact text geometry).
cellNB :: Int -> Int -> [Block] -> Cell
cellNB col span bs = (cellOf col span bs) { cellBorders = CellBorders noBorder noBorder noBorder noBorder noBorder noBorder }

allBorders :: CellBorders
allBorders = let b = Border BsSingle (pt 1) 0 black in CellBorders b b b b noBorder noBorder

rowOf :: [Cell] -> Row
rowOf cs = Row (Seq.fromList cs) False False RhAuto 0 0

tableOf :: [Twip64] -> [Row] -> Block
tableOf grid rows = BTable (Table grid TwAuto TblFixed AlLeft 0 0 noBoxBorders (Seq.fromList rows))

tableTests :: (String -> Bool -> IO ()) -> IO ()
tableTests check = do
  let t = tableOf [pt 100, pt 200] [ rowOf [cellOf 0 1 [txt "a"], cellOf 1 1 [txt "b"]]
                                   , rowOf [cellOf 0 2 [txt "wide"]] ]
      pl = one (pages ((docOf sp0 [t, txt "after"])))
      runsOf p = sort [ (prTop r, prX r, T.concat (map lgSrc (prGlyphs r))) | ItGlyphs r <- layBody p ]
  check "doclayout: table cells sit in their grid columns with their margins, rows stack below their top rules"
    (runsOf pl == [(pt 73, pt 77, "a"), (pt 73, pt 177, "b"), (pt 84, pt 77, "wide"), (pt 95, pt 72, "after")])
  check "doclayout: collapsed borders draw each shared edge"
    (let rules = [ r | ItRule r <- layBody pl ] in length rules >= 7)
  let strong = strongerBorder (Border BsSingle (pt 1) 0 black) (Border BsDouble (pt 2) 0 black)
  check "doclayout: the stronger border wins a shared edge"
    (bdStyle strong == BsDouble)
  -- Splitting across pages with a repeating header row.
  let hdrRow = (rowOf [cellNB 0 1 [txt "H1"], cellNB 1 1 [txt "H2"]]) { rowHeader = True }
      body k = rowOf [cellNB 0 1 [txt (T.pack ("r" ++ show k))], cellNB 1 1 [txt "x"]]
      big = tableOf [pt 100, pt 100] (hdrRow : [ body k | k <- [1 .. 150 :: Int] ])
      bigDoc = docOf sp0 [big]
      bps = pages bigDoc
  check "doclayout: a long table splits across pages, a row at a time"
    (length bps == 3 && all (\p -> length (pageText p) == 64) (take 2 bps))
  check "doclayout: header rows repeat at the top of continuation pages"
    (all (\p -> take 1 (pageText p) == ["H1H2"] || take 1 (map (T.filter (/= ' ')) (pageText p)) == ["H1H2"]) bps)
  check "doclayout: table checkpoints address rows"
    (case drop 1 (pageStarts (envOf bigDoc) bigDoc) of
       (s : _) -> psResume s == BCTable 64 IM.empty
       [] -> False)
  -- A row taller than the page splits with per-cell cursors.
  let tallRow = rowOf [cellOf 0 1 [ txt (T.pack (show k)) | k <- [1 .. 100 :: Int] ], cellOf 1 1 [txt "short"]]
      tallDoc = docOf sp0 [tableOf [pt 100, pt 100] [tallRow]]
      tsts = pageStarts (envOf tallDoc) tallDoc
  check "doclayout: a row taller than a page splits, each cell keeping its cursor"
    (length tsts == 2 && case psResume (tsts !! 1) of
       BCTable 0 m -> IM.lookup 0 m == Just (CCAt 64 BCStart) && IM.lookup 1 m == Just CCDone
       _ -> False)
  let cant = docOf sp0 ([ txt "f" | _ <- [1 .. 60 :: Int] ] ++ [tableOf [pt 100] [(rowOf [cellOf 0 1 [ txt "c" | _ <- [1 .. 8 :: Int] ]]) { rowCantSplit = True }]])
  check "doclayout: a can't-split row moves to the next page whole"
    (map (length . pageText) (pages cant) == [60, 8])
  let cantTall = docOf sp0 [tableOf [pt 100] [(rowOf [cellOf 0 1 [ txt "c" | _ <- [1 .. 100 :: Int] ]]) { rowCantSplit = True }]]
  check "doclayout: a can't-split row taller than a page splits anyway"
    (map (length . pageText) (pages cantTall) == [64, 36])
  -- Vertical merges.
  let merged = tableOf [pt 100, pt 100]
                 [ rowOf [ (cellNB 0 1 [txt "m1", txt "m2", txt "m3"]) { cellRowSpan = 2 }, cellNB 1 1 [txt "a"] ]
                 , rowOf [ (cellNB 0 1 []) { cellRowSpan = 0 }, cellNB 1 1 [txt "b"] ] ]
      mp = one (pages ((docOf sp0 [merged, txt "after"])))
  check "doclayout: a merged cell spans its rows and the last row grows to fit it"
    (lookup "after" [ (tx, y) | (y, _, tx) <- bodyLines (layBody mp) ] == Just (pt 102))
  -- Auto-fit widths.
  let auto = Table [pt 50, pt 50] TwAuto TblAutoFit AlLeft 0 0 noBoxBorders
                   (Seq.fromList [rowOf [cellOf 0 1 [txt "abcdefghijklmnop"], cellOf 1 1 [txt "b"]]])
      mm = measureTable (\_ bs -> (sum [ 5 * pt (T.length t) | BPar p <- toList bs, IRun _ t <- toList (parInlines p) ], 0)) auto
  check "doclayout: auto-fit widens a column to its widest unbreakable content"
    (head (columnWidths (Just mm) auto (pt 468)) == pt 90)
  check "doclayout: auto-fit tables are measured once, in the environment"
    (let d = docOf sp0 [BTable auto] in isJust (tableMeasure (envOf d) 0) && isNothing (tableMeasure (envOf d) 1))
  -- Nested tables.
  let inner = tableOf [pt 50] [rowOf [cellOf 0 1 [txt "deep"]]]
      outer = tableOf [pt 200] [rowOf [cellOf 0 1 [txt "outer", inner]]]
  check "doclayout: a nested table is laid out inside its cell"
    (sort (pageText (head (pages (docOf sp0 [outer])))) == ["deep", "outer"])
  -- Rotated text.
  let rot = tableOf [pt 30] [ (rowOf [(cellOf 0 1 [txt "up"]) { cellTextDir = TdBtLr }]) { rowHeight = RhExact (pt 60) } ]
      rp = one (pages ((docOf sp0 [rot])))
  check "doclayout: rotated cell text is in a turned frame"
    (not (null [ () | fr <- framesOf (layBody rp), frTurn fr == 3 ]))

------------------------------------------------------------------------------
-- Footnotes and endnotes

noteTests :: (String -> Bool -> IO ()) -> IO ()
noteTests check = do
  let fn = IM.fromList [(5, Seq.fromList [par [INoteMark rp0, run " the note"]])]
      dm = (docOf sp0 [par [run "ref", IFootnoteRef rp0 5 Nothing], txt "more"]) { dmFootnotes = fn }
      pl = one (pages (dm))
      noteLines = bodyLines (layFootnotes pl)
  check "doclayout: a footnote reference prints its number and the note goes to the page bottom"
    (head (pageText pl) == "ref1" && map (\(_, _, t) -> t) noteLines == ["1 the note"])
  check "doclayout: the footnote area sits above the bottom margin with a separator"
    (case noteLines of
       [(y, _, _)] -> y + pt 10 == pt 720 && not (null [ () | ItRule _ <- layFootnotes pl ])
       _ -> False)
  -- Many references: notes take room from the body.
  let manyFn = IM.fromList [ (k, Seq.fromList [ txt (T.pack ("note " ++ show k)) ]) | k <- [1 .. 80] ]
      many = (docOf sp0 [ par [run "x", IFootnoteRef rp0 k Nothing] | k <- [1 .. 80] ]) { dmFootnotes = manyFn }
      mps = pages many
      msts = pageStarts (envOf many) many
  check "doclayout: footnotes are numbered in order across pages"
    (let marks = concatMap pageText mps in take 3 marks == ["x1", "x2", "x3"] && last marks == "x80")
  check "doclayout: every note is set exactly once"
    (sort (concat [ map (\(_, _, t) -> t) (bodyLines (layFootnotes p)) | p <- mps ]) == sort [ T.pack ("note " ++ show k) | k <- [1 .. 80 :: Int] ])
  check "doclayout: body and notes never overlap"
    (and [ maximum (0 : [ prBottom r | ItGlyphs r <- layBody p ]) <= minimum (maxTwip64 : [ prTop r | ItGlyphs r <- layFootnotes p ]) | p <- mps ])
  check "doclayout: footnote checkpoints advance"
    (and (zipWith pageStartAdvances msts (drop 1 msts)) && fsDone (psFootnotes (last msts)) < 80)
  -- A long note continues on the next page.
  let longFn = IM.fromList [(1, Seq.fromList [ txt (T.pack ("line " ++ show k)) | k <- [1 .. 120 :: Int] ])]
      ld = (docOf sp0 [par [run "r", IFootnoteRef rp0 1 Nothing]]) { dmFootnotes = longFn }
      lsts = pageStarts (envOf ld) ld
  check "doclayout: a long footnote continues on following pages, strictly monotone"
    (length lsts >= 2 && isJust (fsCont (psFootnotes (lsts !! 1)))
       && and (zipWith pageStartAdvances lsts (drop 1 lsts))
       && sum [ length (bodyLines (layFootnotes (fst (layoutPage (envOf ld) ld s)))) | s <- lsts ] == 120)
  -- Restart per page.
  let perPage = many { dmFootnotePr = (dmFootnotePr many) { npRestart = NrEachPage } }
  check "doclayout: footnote numbers can restart on every page"
    (let ps = pages perPage in all (\p -> take 1 (pageText p) == ["x1"]) (take 2 ps))
  -- Endnotes at the end of the document.
  let en = IM.fromList [(9, Seq.fromList [par [INoteMark rp0, run " end"]])]
      ed = (docSects [(sp0, [par [run "e", IEndnoteRef rp0 9 1 Nothing]])])
             { dmEndnotes = en, dmEndnotePr = defaultEndnoteProps { npFmt = NfDecimal } }
      ed' = ed { dmSections = fmap (\s -> s { secEndnotes = Seq.singleton (SectEndnote 9 1) }) (dmSections ed) }
      ep = one (pages (ed'))
  check "doclayout: endnotes follow the body at the end of the document"
    (pageText ep == ["e1", "1 end"])
  let longEn = ed' { dmEndnotes = IM.fromList [(9, Seq.fromList [ txt "en" | _ <- [1 .. 100 :: Int] ])] }
      ests = pageStarts (envOf longEn) longEn
  check "doclayout: endnotes continue on FlowEndnotes pages"
    (length ests == 2 && case psMode (ests !! 1) of
       FlowEndnotes c -> ecNote c == 0 && ecBlock c > 0
       _ -> False)

------------------------------------------------------------------------------
-- Sections

sectionTests :: (String -> Bool -> IO ()) -> IO ()
sectionTests check = do
  let land = sp0 { spPageW = twipsT 15840, spPageH = twipsT 12240 }
      dm = docSects [(sp0, [txt "portrait"]), (land { spBreak = SbNextPage }, [txt "landscape"])]
      sts = pageStarts (envOf dm) dm
  check "doclayout: a next-page section starts a page with its own size"
    (map psSect sts == [0, 1] && map (pageStartSize dm) sts == [(twipsT 12240, twipsT 15840), (twipsT 15840, twipsT 12240)]
       && map psFirstOfSect sts == [True, True])
  let odd' = docSects [(sp0, [txt "one"]), (sp0 { spBreak = SbOddPage }, [txt "two"])]
      osts = pageStarts (envOf odd') odd'
  check "doclayout: an odd-page section after page 1 inserts a parity blank"
    (map psMode osts == [FlowNormal, FlowPendingBlank, FlowNormal] && map psSectPage osts == [1, 2, 3]
       && map psFirstOfSect osts == [True, False, True] && map psSect osts == [0, 1, 1])
  check "doclayout: the parity blank is empty"
    (null (pageItems (fst (layoutPage (envOf odd') odd' (osts !! 1)))))
  let evn = docSects [(sp0, [txt "one"]), (sp0 { spBreak = SbEvenPage }, [txt "two"])]
  check "doclayout: an even-page section after page 1 needs no blank"
    (length (pageStarts (envOf evn) evn) == 2)
  let restart = docSects [(sp0, [txt "one"]), (sp0 { spBreak = SbOddPage, spPgNum = PgNum (Just 4) NfDecimal }, [txt "two"])]
  check "doclayout: a restart of the wrong parity gets no blank"
    (map psSectPage (pageStarts (envOf restart) restart) == [1, 4])
  let cont = docSects [(sp0, [txt "top"]), (sp0 { spBreak = SbContinuous }, [txt "below"])]
      cp = one (pages (cont))
  check "doclayout: a continuous section continues on the same page"
    (pageText cp == ["top", "below"] && laySect cp == 0)
  let cols = sp0 { spBreak = SbContinuous, spCols = [Column (pt 216) (pt 36), Column (pt 216) 0], spColSep = True }
      balanced = docSects [(sp0, [txt "top"]), (cols, [ txt (T.pack (show k)) | k <- [1 .. 20 :: Int] ]), (sp0 { spBreak = SbContinuous }, [txt "end"])]
      bp = one (pages (balanced))
      bl = [ (prTop r, prX r, T.concat (map lgSrc (prGlyphs r))) | ItGlyphs r <- layBody bp ]
  check "doclayout: a continuous multi-column section is balanced"
    (length [ () | (_, x, _) <- bl, x == pt 72 ] == 12 && length [ () | (_, x, _) <- bl, x == pt 324 ] == 10)
  check "doclayout: the section after a balanced one starts below it"
    (lookup "end" [ (t, y) | (y, _, t) <- bl ] == Just (pt 82 + pt 100))
  check "doclayout: columns get a separator rule"
    (not (null [ () | ItRule r <- layBody bp, ruX0 r == ruX1 r ]))
  let many = docSects [ (sp0 { spBreak = SbOddPage }, [txt "s"]) | _ <- [1 .. 6 :: Int] ]
      msts = pageStarts (envOf many) many
  check "doclayout: page numbers and parity blanks stay consistent across many sections"
    (all (\s -> psMode s /= FlowNormal || odd (psSectPage s)) msts && and (zipWith pageStartAdvances msts (drop 1 msts)))

------------------------------------------------------------------------------
-- Floats

floatTests :: (String -> Bool -> IO ()) -> IO ()
floatTests check = do
  let fo wrap = FloatObj (FloatPos RelMargin (FpOffset 0)) (FloatPos RelParagraph (FpOffset 0))
                  (pt 100) (pt 50) 0 0 0 (pt 10) wrap False 0 False True (ObjPlaceholder "box")
      floated w = BPar (Par defaultParProps 0 Nothing rp0 (Seq.fromList [IAnchor 0, run (wordsN 120)]) (Seq.singleton (fo w)))
      sq = one (pages ((docOf sp0 [floated (WrapSquare WsBoth)])))
      ls = bodyLines (layBody sq)
  check "doclayout: square wrap moves the lines beside a float to its right"
    (take 5 (map (\(_, x, _) -> x) ls) == replicate 5 (pt 182) && (\(_, x, _) -> x) (ls !! 5) == pt 72)
  check "doclayout: the float is placed in the body layer at its box"
    ([ poBox o | ItObject o <- layBody sq ] == [Box (pt 72) (pt 72) (pt 100) (pt 50)])
  let tb = one (pages ((docOf sp0 [floated WrapTopBottom])))
  check "doclayout: top-and-bottom wrap puts the text below the float"
    (case bodyLines (layBody tb) of
       ((y, x, _) : _) -> y == pt 122 && x == pt 72
       _ -> False)
  let nw = one (pages ((docOf sp0 [floated WrapNone])))
      behind = (fo WrapNone) { foBehind = True }
      bh = one (pages ((docOf sp0 [BPar (Par defaultParProps 0 Nothing rp0 (Seq.fromList [IAnchor 0, run "x"]) (Seq.singleton behind))])))
  check "doclayout: no wrap leaves the text alone; in front or behind by layer"
    ((\(_, x, _) -> x) (head (bodyLines (layBody nw))) == pt 72 && length (layFront nw) == 1 && length (layBehind bh) == 1)
  -- A float positioned above its anchor makes the page re-flow once.
  let pageF = (fo (WrapSquare WsBoth)) { foPosV = FloatPos RelMargin (FpOffset 0) }
      reflow = docOf sp0 [ txt "one", txt "two", BPar (Par defaultParProps 0 Nothing rp0 (Seq.fromList [IAnchor 0, run "three"]) (Seq.singleton pageF)) ]
      rp = one (pages (reflow))
  check "doclayout: a float above its anchor is honoured by a re-flow of the page"
    (all (\(_, x, _) -> x == pt 182) (bodyLines (layBody rp)))
  let split = docOf sp0 [ txt "f" | _ <- [1 .. 62 :: Int] ] `withLast` floated (WrapSquare WsBoth)
      ssts = pageStarts (envOf split) split
  check "doclayout: a split paragraph never places its float twice"
    (length [ () | s <- ssts, ItObject _ <- pageItems (fst (layoutPage (envOf split) split s)) ] == 1
       && case psResume (last ssts) of
            BCPar _ _ placed -> IS.member 0 placed
            _ -> False)
  check "doclayout: resolveFloat keeps a float on the page"
    (let rf = FloatRefs (Box 0 0 (pt 600) (pt 800)) (Box (pt 72) (pt 72) (pt 456) (pt 656)) (Box (pt 72) (pt 72) (pt 456) (pt 656)) 0 0 0 False
     in resolveFloat rf ((fo WrapNone) { foPosH = FloatPos RelPage (FpOffset (pt 5000)) }) == Box (pt 500) 0 (pt 100) (pt 50))
  where
    withLast d b = d { dmBlocks = dmBlocks d Seq.|> b, dmSections = fmap (\s -> s { secCount = secCount s + 1 }) (dmSections d) }

------------------------------------------------------------------------------
-- Painting

paintTests :: (String -> Bool -> IO ()) -> IO ()
paintTests check = do
  let dm = docOf sp0 [txt (wordsN 40), par [run "n ", IField rp0 FldNumPages Nothing ""]]
      env = envOf dm
      pl = fst (layoutPage env dm (initialPageStart dm))
      pe tot = PaintEnv env (const Nothing) (const Nothing) tot (const Nothing)
      (sc, gs) = paintPage (pe (Just 12)) dm pl
  check "docpaint: the paper comes first and the bounds are the page"
    (scBounds sc == Rect 0 0 612 792 && case scCmds sc of
       (CFill _ _ _ _ : _) -> True
       _ -> False)
  check "docpaint: one selection glyph per character, in order, with line bands"
    (T.concat (map pgText gs) == T.concat (pageText pl) `T.append` "12" || T.concat (map pgText gs) == T.concat (pageText pl) `T.append` "12")
  check "docpaint: selection glyphs are numbered in reading order"
    (map pgSeq gs == [0 .. length gs - 1] && all (\g -> pgX0 g <= pgX1 g && pgTop g <= pgBot g) gs)
  check "docpaint: NUMPAGES shows the total, or an ellipsis while it is unknown"
    (T.isSuffixOf "12" (T.concat (map pgText gs))
       && T.isSuffixOf "\x2026" (T.concat (map pgText (snd (paintPage (pe Nothing) dm pl)))))
  let tbox = TextBox { tbBlocks = Seq.fromList [txt "boxed words"], tbInsL = 0, tbInsT = 0, tbInsR = 0, tbInsB = 0
                     , tbVAlign = VaTop, tbDir = TdLrTb, tbWrap = True }
      shapeD = Drawing { drW = pt 200, drH = pt 50
                       , drShapes = [ Shape { shXfrm = identityXfrm { xfX = pt 10, xfY = pt 5, xfW = pt 180, xfH = pt 40 }
                                            , shKind = SkGeom GeomNone (ShapeStyle FillNone Nothing) (Just tbox) } ] }
      ddoc = docOf sp0 [par [IObject (InlineObj rp0 (pt 200) (pt 50) (ObjDrawing shapeD))]]
      dpl = fst (layoutPage (envOf ddoc) ddoc (initialPageStart ddoc))
      (_, dgs) = paintPage (PaintEnv (envOf ddoc) (const Nothing) (const Nothing) Nothing (const Nothing)) ddoc dpl
  check "docpaint: text-box text is selectable, placed where the drawing puts it"
    (T.concat (map pgText dgs) == "boxed words"
       && case dgs of
            (g : _) -> abs (pgX0 g - (72 + 10)) < 0.01 && pgDir g == 0
            [] -> False)
  let img = ImageRef "word/media/a.png" Nothing ImgRaster noCrop 100000
      idoc = docOf sp0 [par [IObject (InlineObj rp0 (pt 50) (pt 40) (ObjImage img))]]
      ipl = fst (layoutPage (envOf idoc) idoc (initialPageStart idoc))
      (isc, _) = paintPage (PaintEnv (envOf idoc) (const Nothing) (const Nothing) Nothing (const Nothing)) idoc ipl
  check "docpaint: a picture with no decode is a placeholder with a note"
    (length (scCmds isc) > 1 && not (null (scNotes isc)))
  check "docpaint: pageImages reports the inline picture with its box"
    (pageImages ipl == [(img, pt 50, pt 40)])

------------------------------------------------------------------------------
-- Fuzz: random models terminate, advance and stay bounded

------------------------------------------------------------------------------
-- Fable review #2 (M1) cases

reviewTests :: (String -> Bool -> IO ()) -> IO ()
reviewTests check = do
  -- B1: thousands of references whose notes cannot all fit: the pending queue
  -- is capped and stays in order, and pages say what was dropped.
  let tiny = rp0 { rpSizeHp = 4 }
      longNote = Seq.fromList [ txt (T.pack ("n" ++ show k)) | k <- [1 .. 3 :: Int] ]
      firstNote = Seq.fromList [ txt "first" | _ <- [1 .. 200 :: Int] ]
      refs = concat [ [IRun tiny "x", IFootnoteRef tiny k Nothing] | k <- [1 .. 2000] ]
      qd = (docOf sp0 [par refs]) { dmFootnotes = IM.fromList ((1, firstNote) : [ (k, longNote) | k <- [2 .. 2000] ]) }
      qenv = envOf qd
      qsts = take 3 (pageStarts qenv qd)
      queues = [ map qnNote (toList (fsQueue (psFootnotes s))) | s <- qsts ]
  check "doclayout: the pending footnote queue is capped and kept in order"
    (length qsts == 3 && all ((<= 1024) . length) queues && maximum (map length queues) == 1024
       && all (\q -> q == sort q) queues
       && any (\st -> "too many footnotes waiting for a page; some not shown" `elem` layNotes (fst (layoutPage qenv qd st))) qsts)
  check "doclayout: consecutive checkpoints carry the queue's tail, not a rebuilt copy"
    (case drop 1 queues of
       (a : b : _) -> case b of
         (h : _) -> dropWhile (/= h) a `isPrefixOfL` b && length (dropWhile (/= h) a) > 0
         [] -> True
       _ -> False)
  -- S1: a continuous section with per-section numbering restarts once, at
  -- its start, not again at the top of the next page.
  let fnSect = (dmFootnotePr emptyDocModel) { npRestart = NrEachSect }
      refPar k = par [run "r", IFootnoteRef rp0 k Nothing]
      s1 = docSects [ (sp0, [refPar 1, refPar 2])
                    , (sp0 { spBreak = SbContinuous, spFootnotePr = Just fnSect }, map refPar [3 .. 90]) ]
      s1d = s1 { dmFootnotes = IM.fromList [ (k, Seq.singleton (txt "n")) | k <- [1 .. 90] ] }
      marks = concatMap pageText (pages s1d)
  check "doclayout: footnote numbers restart at a continuous section, and not again on its next page"
    (take 3 marks == ["r1", "r2", "r1"] && length marks == 90 && marks !! 70 == "r69")
  -- S3: a float positioned at the page top whose anchor the re-flow pushes to
  -- the next page leaves no hole behind.
  let bigF = FloatObj (FloatPos RelMargin (FpOffset 0)) (FloatPos RelMargin (FpOffset 0))
                      (pt 300) (pt 300) 0 0 0 0 WrapTopBottom False 0 False True (ObjPlaceholder "f")
      anchored = BPar (Par defaultParProps 0 Nothing rp0 (Seq.fromList [IAnchor 0, run "anchor"]) (Seq.singleton bigF))
      s3 = docOf sp0 ([ txt "f" | _ <- [1 .. 60 :: Int] ] ++ [anchored])
      s3p = pages s3
  check "doclayout: a float whose anchor the re-flow moves on leaves no hole"
    (case s3p of
       (p1 : p2 : _) -> (case bodyLines (layBody p1) of
                           ((y, _, _) : _) -> y == pt 72
                           [] -> False)
                        && null [ () | ItObject _ <- pageItems p1 ] && not (null [ () | ItObject _ <- pageItems p2 ])
       _ -> False)
  -- S8 (b), (c): spacing that adds up, and shrinking only in Word 2013+ mode.
  let addUp = (docOf sp0 [parP defaultParProps { ppSpaceAfter = pt 6 } [run "one"], parP defaultParProps { ppSpaceBefore = pt 4 } [run "two"]])
                { dmSettings = defaultSettings { setNoHtmlParaSpacing = True } }
  check "doclayout: doNotUseHTMLParagraphAutoSpacing adds the spacing up"
    (baselines (layBody (one (pages addUp))) == [pt 80, pt 100])
  let old14 = (docOf sp0 [parP defaultParProps { ppAlign = AlBoth } [run (wordsN 19)]]) { dmSettings = defaultSettings { setCompatMode = 14 } }
  check "doclayout: justified spaces shrink only in compatibility mode 15"
    (map (\(_, _, t) -> length (T.words t)) (bodyLines (layBody (one (pages old14)))) == [18, 1])
  -- N1: a table resumed in rows that hold no paragraph keeps the page's ordinal.
  let mergedRows = [ rowOf [ (cellNB 0 1 [ txt (T.pack (show k)) | k <- [1 .. 120 :: Int] ]) { cellRowSpan = 40 } ] ]
                   ++ [ rowOf [ (cellNB 0 1 []) { cellRowSpan = 0 } ] | _ <- [2 .. 40 :: Int] ]
      n1 = docOf sp0 [tableOf [pt 100] mergedRows, txt "after"]
      n1s = pageStarts (envOf n1) n1
  check "doclayout: psParOrd never jumps to the end inside a merged table"
    (all ((< dmParCount n1 - 1) . psParOrd) (take (length n1s - 1) n1s)
       && and (zipWith (<=) (map psParOrd n1s) (drop 1 (map psParOrd n1s))))
  -- N2: an unbreakable run longer than the break window never breaks inside a cluster.
  let clus = docOf sp0 [txt (T.cons 'a' (T.replicate 9000 "\x0301") `T.append` " b")]
      firsts = [ T.take 1 t | (_, _, t) <- concatMap (bodyLines . layBody) (pages clus) ]
  check "doclayout: a forced break past the break window keeps clusters whole"
    (all (\f -> f /= "\x0301") firsts)
  -- Review #3, S3: an unwrapped text-box line and a text box's whole text are
  -- bounded, cut with a note.
  let benv = envOf (docOf sp0 [])
      bdm = docOf sp0 []
      boxLines (items, _, _) = [ t | (_, _, t) <- bodyLines items ]
      longLine = layoutBox benv bdm 1 (pt 100) False Nothing (Seq.fromList [txt (T.replicate 3000 "abcd "), txt "next"])
      (_, _, llNotes) = longLine
  check "doclayout: an unwrapped text-box line is cut at its cap, the next paragraph kept"
    ((case boxLines longLine of
       [a, b] -> T.length a <= 1000 && T.length a > 900 && b == "next"
       _ -> False)
       && "a text box line too long to show whole was cut" `elem` llNotes)
  let bigBox = layoutBox benv bdm 1 (pt 400) True Nothing (Seq.fromList [ txt (wordsN 100) | _ <- [1 .. 200 :: Int] ])
      (_, _, bbNotes) = bigBox
  check "doclayout: a text box's text is capped in total, with a note"
    (sum (map T.length (boxLines bigBox)) <= 20000
       && sum (map T.length (boxLines bigBox)) > 15000
       && "a text box with too much text was cut" `elem` bbNotes)
  -- Review #3: vertical inside/outside alignment follows the binding (Word):
  -- outside is the bottom on an odd page and the top on an even one.
  let vfo al = FloatObj (FloatPos RelMargin (FpOffset 0)) (FloatPos RelPage (FpAlign al))
                        (pt 100) (pt 50) 0 0 0 0 WrapNone False 0 False True (ObjPlaceholder "v")
      vrf ev = FloatRefs (Box 0 0 (pt 600) (pt 800)) (Box (pt 72) (pt 72) (pt 456) (pt 656)) (Box (pt 72) (pt 72) (pt 456) (pt 656)) 0 0 0 ev
      vy ev al = bxY (resolveFloat (vrf ev) (vfo al))
  check "doclayout: vertical outside is the bottom on odd pages, the top on even; inside mirrors it"
    (vy False FaOutside == pt 750 && vy True FaOutside == 0 && vy False FaInside == 0 && vy True FaInside == pt 750)
  where
    isPrefixOfL [] _ = True
    isPrefixOfL _ [] = False
    isPrefixOfL (x : xs) (y : ys) = x == y && isPrefixOfL xs ys

-- Review #4 B1: the auto-fit measurements kept in the environment for the
-- document's lifetime hold numbers, not the measured cells' shaped units.
-- (Needs the RTS stat counters, +RTS -T, as the suite runs with.)
memoryTests :: (String -> Bool -> IO ()) -> IO ()
memoryTests check = do
  on <- getRTSStatsEnabled
  if not on then check "doclayout: auto-fit measurements retain no units (no RTS stats; skipped)" True else do
    let cellTxt = T.replicate 40 "lorem "
        autoT = BTable (Table [pt 100, pt 100, pt 100, pt 100] TwAuto TblAutoFit AlLeft 0 0 noBoxBorders
                         (Seq.fromList [ rowOf [ cellOf c 1 [txt cellTxt] | c <- [0 .. 3] ] | _ <- [1 .. 25 :: Int] ]))
        dm = docOf sp0 (concat (replicate 12 [autoT, txt "between"]))
        env = envOf dm
        live = gcdetails_live_bytes . gc <$> (performMajorGC >> getRTSStats)
    _ <- evaluate (length (show dm))
    l0 <- live
    -- Paginate (which reads the measurements as layout needs them) and keep
    -- the environment alive across the collection.
    n <- evaluate (length (pageStarts env dm))
    l1 <- live
    total <- evaluate (sum [ a + b | k <- [0 .. 23], Just cols <- [tableMeasure env k], (a, b) <- cols ])
    check "doclayout: auto-fit measurements retain no shaped units"
      (n > 1 && total > 0 && l1 < l0 + 4 * 1024 * 1024)

-- Review #4 S2: a character no face has is drawn as a missing-glyph box (the
-- face's empty .notdef replaced), at a sensible advance, with a page note.
-- Skipped when the system font is absent.
missingGlyphTests :: (String -> Bool -> IO ()) -> IO ()
missingGlyphTests check = do
  let path = "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf"
  ex <- doesFileExist path
  mf <- if ex then either (const Nothing) Just . parseFont <$> BS.readFile path else pure Nothing
  case mf of
    Nothing -> check "docpaint: missing glyphs (no Liberation Sans; skipped)" True
    Just f -> do
      let face = DocFace (FaceId 1) f 1 False False False Nothing 0
          ft = FaceTable (IM.singleton 1 face) M.empty [FaceId 1] 1 []
          paintOf t =
            let dm = docOf sp0 [txt t]
                env = mkLayoutEnv ft dm
                pl = fst (layoutPage env dm (initialPageStart dm))
            in (pl, paintPage (PaintEnv env (const Nothing) (const Nothing) Nothing (const Nothing)) dm pl)
          (mpl, (msc, mgs)) = paintOf "a\x4E2D b"
          (_, (osc, _)) = paintOf "ab"
          glyphsOf sc = [ (k, p) | CGlyphs _ _ gl <- scCmds sc, Glyph _ k p <- gl ]
          note = "some characters have no glyph in an installed font"
          xs = [ pgX0 g | g <- mgs ]
      check "docpaint: a character no face has is drawn as a box, with a page note"
        (length (glyphsOf msc) == 4 && length (filter (not . null . snd) (glyphsOf msc)) == 3
           && note `elem` scNotes msc && note `notElem` scNotes osc
           && T.concat (map pgText mgs) == "a\x4E2D b" && T.concat (pageText mpl) == "a\x4E2D b")
      check "docpaint: the missing glyph takes at least half an em"
        (case xs of
           (_ : x1 : x2 : _) -> x2 - x1 >= 5.5 - 0.01
           _ -> False)

fuzzTests :: (String -> Bool -> IO ()) -> IO ()
fuzzTests check = do
  let models = [ randomDoc s | s <- [1 .. 40] ]
      ok dm =
        let env = (envOf dm) { leCaps = defaultLayoutCaps { lcMaxPages = 400 } }
            sts = pageStarts env dm
        in length sts < 400 && and (zipWith pageStartAdvances sts (drop 1 sts))
           && all (\s -> fst (layoutPage env dm s) == fst (layoutPage env dm s)) (take 3 sts)
           && and [ snd (layoutPage env dm a) == Just b | (a, b) <- take 30 (zip sts (drop 1 sts)) ]
  check "doclayout: random models paginate, every checkpoint advancing"
    (all ok models)
  check "doclayout: hostile models (tiny exact lines, huge words, empty cells) terminate"
    (all ok hostile)
  where
    hostile =
      [ docOf sp0 [ parP defaultParProps { ppLine = LineExact 1 } [run "x"] | _ <- [1 .. 3000 :: Int] ]
      , docOf sp0 [ txt (T.replicate 2000 "y") | _ <- [1 .. 5 :: Int] ]
      , docOf sp0 [ tableOf [pt 1] [ rowOf [cellOf 0 1 []] | _ <- [1 .. 50 :: Int] ] ]
      , docOf sp0 [ par (replicate 50 (IBreak rp0 BrPage)) ]
      , docOf sp0 { spCols = replicate 45 (Column (pt 10) 0) } [ txt (wordsN 300) ]
      , docOf sp0 [ tableOf [pt 100] [ rowOf [cellOf 0 1 [tableOf [pt 90] [rowOf [cellOf 0 1 [ txt "n" | _ <- [1 .. 200 :: Int] ]]]]] ] ]
      ]

-- A deterministic pseudo-random model.
randomDoc :: Int -> DocModel
randomDoc seed = docOf sp { spCols = cols } blocks
  where
    rs = iterate (\x -> (x * 1103515245 + 12345) `mod` 2147483648) (seed * 7919 + 1)
    r k = rs !! k
    nb = 5 + r 1 `mod` 40
    cols = if r 2 `mod` 3 == 0 then [Column (pt 220) (pt 28), Column (pt 220) 0] else [Column (pt 468) 0]
    sp = sp0
    blocks = [ mk k | k <- [0 .. nb - 1] ]
    mk k =
      let v = r (10 + k)
      in case v `mod` 7 of
           0 -> tableOf [pt 100, pt 150] [ rowOf [cellOf 0 1 [txt (wordsN (v `mod` 30))], cellOf 1 1 [txt "c"]] | _ <- [1 .. 1 + v `mod` 20] ]
           1 -> par [run "br", IBreak rp0 (if even v then BrPage else BrColumn), run (wordsN (v `mod` 50))]
           2 -> parP defaultParProps { ppKeepNext = True, ppSpaceBefore = pt (v `mod` 20) } [run (wordsN (v `mod` 10))]
           3 -> parP defaultParProps { ppKeepLines = True, ppLine = LineAuto (120 + v `mod` 400) } [run (wordsN (v `mod` 400))]
           4 -> parP defaultParProps { ppAlign = AlBoth, ppIndLeft = pt (v `mod` 100) } [run (wordsN (v `mod` 200)), ITab rp0, run "t"]
           5 -> parP defaultParProps { ppPageBreakBefore = odd v } [run (wordsN (1 + v `mod` 80))]
           _ -> txt (wordsN (v `mod` 120))
