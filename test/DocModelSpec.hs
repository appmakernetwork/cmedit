{-# LANGUAGE OverloadedStrings #-}
-- | Tests for the frozen contracts of the graphical DOCX page view (plan
-- 0043, milestone M0): "Cmedit.DocModel"'s unit conversions and helpers,
-- "Cmedit.DocLayoutTypes"' checkpoint equality and progress measure, and
-- the totality of the placeholder bodies the workstreams start from
-- ("Cmedit.TextShape", "Cmedit.DocLayout", the object renderers).
--
-- Spec.hs calls 'docModelSpec' with its own @check@. The workstreams' own
-- behaviour is tested in their own spec files; what is pinned here is what
-- they all rely on.
module DocModelSpec (docModelSpec) where

import qualified Data.IntMap.Strict as IM
import qualified Data.IntSet as IS
import Data.List (sort)
import qualified Data.Sequence as Seq
import qualified Data.Text as T

import Cmedit.Chart (renderChart)
import Cmedit.DocLayout
import Cmedit.DocLayoutTypes
import Cmedit.DocModel
import Cmedit.DocObject
import Cmedit.DocxDraw (nullDrawEnv, renderDrawing)
import Cmedit.MathLayout (layoutMath)
import Cmedit.Scene (Color(..), black)
import Cmedit.TextShape

docModelSpec :: (String -> Bool -> IO ()) -> IO ()
docModelSpec check = do
  unitTests check
  helperTests check
  walkTests check
  checkpointTests check
  shapeTests check
  objectTests check

------------------------------------------------------------------------------

unitTests :: (String -> Bool -> IO ()) -> IO ()
unitTests check = do
  check "docmodel: a point is 1280 units in every OOXML unit"
    (twipsT 20 == 1280 && halfPtsT 2 == 1280 && eighthPtsT 8 == 1280 && ptsT 1 == 1280
       && emuToTwip64 12700 == 1280 && ptToTwip64 1 == 1280)
  check "docmodel: an inch is 92160 units (1440 twips, 914400 EMU)"
    (inchesT 1 == 92160 && twipsT 1440 == 92160 && emuToTwip64 914400 == 92160)
  check "docmodel: 635 EMU are exactly 64 units"
    (emuToTwip64 635 == 64 && emuToTwip64 0 == 0)
  -- 1 EMU = 64/635 unit: rounding to nearest means |result*635 - emu*64| <= 317.
  let emus = [0 .. 2000] ++ [9525, 12699, 12700, 12701, 360000, 914399, 914401, 7560000, 10692000, 123456789]
      err e = abs (fromIntegral (emuToTwip64 e) * 635 - fromIntegral e * 64 :: Integer)
  check "docmodel: EMU conversion rounds to nearest (error at most 317/635 unit, under 1/2560 pt)"
    (all (\e -> err e <= 317) emus)
  check "docmodel: EMU conversion is odd-symmetric"
    (all (\e -> emuToTwip64 (negate e) == negate (emuToTwip64 e)) emus)
  check "docmodel: EMU conversion is monotone"
    (and (zipWith (<=) (map emuToTwip64 [0 .. 2000]) (map emuToTwip64 [1 .. 2001])))
  check "docmodel: EMU rounding goes to the nearer unit, not down"
    (emuToTwip64 5 == 1 && emuToTwip64 4 == 0 && emuToTwip64 15 == 2)
  check "docmodel: absurd attribute values clamp instead of overflowing"
    (emuToTwip64 maxBound == maxTwip64 && emuToTwip64 minBound == negate maxTwip64
       && twipsT maxBound <= maxTwip64 && twipsT minBound >= negate maxTwip64
       && halfPtsT maxBound <= maxTwip64 && eighthPtsT maxBound <= maxTwip64
       && ptsT maxBound <= maxTwip64 && inchesT maxBound <= maxTwip64)
  check "docmodel: ptToTwip64 is total (NaN, infinities, huge values)"
    (ptToTwip64 (0 / 0) == 0 && ptToTwip64 (1 / 0) == 0 && ptToTwip64 1e300 == maxTwip64
       && ptToTwip64 (-1e300) == negate maxTwip64 && ptToTwip64 0.5 == 640)
  check "docmodel: units convert to points exactly"
    (twip64ToPt 1280 == 1 && twip64ToPt (twipsT 12240) == 612 && twip64ToPt 1 == 1 / 1280)
  check "docmodel: pct50Of (fiftieths of a percent)"
    (pct50Of 5000 12345 == 12345 && pct50Of 2500 100 == 50 && pct50Of 0 100 == 0
       && pct50Of (-5) 100 == 0 && pct50Of 1 5000 == 1 && pct50Of maxBound 10 == 100)
  check "docmodel: pct100kOf (thousandths of a percent, signed)"
    (pct100kOf 100000 777 == 777 && pct100kOf 50000 100 == 50 && pct100kOf (-50000) 100 == -50
       && pct100kOf 100000 (-9) == -9)
  check "docmodel: line240Of (240ths of a line)"
    (line240Of 240 15360 == 15360 && line240Of 480 15360 == 30720 && line240Of 276 15360 == 17664
       && line240Of 0 15360 == 64 && line240Of (-7) 240 == 1)
  check "docmodel: angleRad (60000ths of a degree)"
    (abs (angleRad 5400000 - pi / 2) < 1e-12 && angleRad 0 == 0 && abs (angleRad 21600000) < 1e-12)

------------------------------------------------------------------------------

helperTests :: (String -> Bool -> IO ()) -> IO ()
helperTests check = do
  check "docmodel: formatNumber decimal and zero-padded"
    (formatNumber NfDecimal 12 == "12" && formatNumber NfDecimalZero 7 == "07"
       && formatNumber NfDecimalZero 10 == "10" && formatNumber NfDecimal (-3) == "-3")
  check "docmodel: formatNumber letters repeat (z, aa, bb, aaa)"
    (map (formatNumber NfLowerLetter) [1, 26, 27, 28, 53] == ["a", "z", "aa", "bb", "aaa"]
       && formatNumber NfUpperLetter 3 == "C" && formatNumber NfLowerLetter 0 == "0")
  check "docmodel: formatNumber roman"
    (map (formatNumber NfUpperRoman) [1, 4, 9, 14, 40, 1994, 2024] == ["I", "IV", "IX", "XIV", "XL", "MCMXCIV", "MMXXIV"]
       && formatNumber NfLowerRoman 3 == "iii" && formatNumber NfUpperRoman 0 == "0")
  check "docmodel: formatNumber chicago, bullet, none"
    (map (formatNumber NfChicago) [1, 2, 5] == ["*", "\x2020", "**"]
       && formatNumber NfBullet 3 == "" && formatNumber NfNone 3 == "")
  check "docmodel: formatNumber is total at the extremes"
    (all (\f -> T.length (formatNumber f maxBound) < 64 && T.length (formatNumber f minBound) < 64)
         [NfDecimal, NfDecimalZero, NfLowerLetter, NfUpperLetter, NfLowerRoman, NfUpperRoman, NfChicago])

  check "docmodel: sanitizeSect leaves the default section alone"
    (sanitizeSect defaultSectProps == defaultSectProps)
  let wild = defaultSectProps
        { spPageW = 5, spPageH = maxTwip64, spMarL = inchesT 30, spMarR = negate (inchesT 30)
        , spMarT = negate (inchesT 1), spMarB = inchesT 400
        , spHdrDist = -9, spFtrDist = maxTwip64, spCols = [], spGrid = DocGrid GridLines (-4) }
      tame = sanitizeSect wild
  check "docmodel: sanitizeSect clamps the page to 0.1-22 inches"
    (spPageW tame == inchesT 1 `div` 10 && spPageH tame == inchesT 22)
  check "docmodel: sanitizeSect leaves a non-negative body with non-negative margins"
    (spMarL tame >= 0 && spMarR tame >= 0 && spMarT tame >= 0 && spMarB tame >= 0
       && sectBodyWidth tame >= 0
       && spPageH tame - spMarT tame - spMarB tame >= inchesT 1 `div` 2)
  check "docmodel: sanitizeSect gives one full-width column when there are none"
    (spCols tame == [Column (sectBodyWidth tame) 0])
  check "docmodel: sanitizeSect bounds header distances and the grid pitch"
    (spHdrDist tame == 0 && spFtrDist tame == spPageH tame && dgLinePitch (spGrid tame) == 0)
  check "docmodel: sanitizeSect is idempotent"
    (sanitizeSect tame == tame)
  let twoCols = defaultSectProps { spCols = [Column (twipsT 4320) (twipsT 720), Column (twipsT 4320) (twipsT 99)] }
      tooWide = defaultSectProps { spCols = [Column (twipsT 9000) (twipsT 720), Column (twipsT 9000) 0] }
      tooMany = defaultSectProps { spCols = replicate 60 (Column 64 0) }
  check "docmodel: sanitizeSect keeps columns that fit and zeroes the last gap"
    (spCols (sanitizeSect twoCols) == [Column (twipsT 4320) (twipsT 720), Column (twipsT 4320) 0])
  check "docmodel: sanitizeSect replaces columns that overflow the body"
    (spCols (sanitizeSect tooWide) == [Column (twipsT 9360) 0])
  check "docmodel: sanitizeSect caps the column count at Word's 45"
    (length (spCols (sanitizeSect tooMany)) == maxTextCols)

  let thin = Border BsSingle (eighthPtsT 4) 0 black
      thick = Border BsSingle (eighthPtsT 12) 0 black
      dbl = Border BsDouble (eighthPtsT 4) 0 black
      grey = Border BsSingle (eighthPtsT 4) 0 (Color 0.5 0.5 0.5 1)
  check "docmodel: strongerBorder: visible beats none, either way round"
    (strongerBorder noBorder thin == thin && strongerBorder thin noBorder == thin
       && strongerBorder noBorder noBorder == noBorder)
  check "docmodel: strongerBorder: wider, then heavier style, then darker"
    (strongerBorder thin thick == thick && strongerBorder thick thin == thick
       && strongerBorder thin dbl == dbl && strongerBorder dbl thin == dbl
       && strongerBorder grey thin == thin && strongerBorder thin grey == thin)
  check "docmodel: strongerBorder a a == a, and ties keep the first"
    (strongerBorder thin thin == thin && strongerBorder dbl dbl == dbl)
  check "docmodel: a zero-width border is not visible"
    (not (borderVisible (Border BsSingle 0 0 black)) && not (borderVisible noBorder) && borderVisible thin)

  check "docmodel: emptyDocModel has one section covering no blocks"
    (Seq.length (dmSections emptyDocModel) == 1 && Seq.null (dmBlocks emptyDocModel)
       && emptyDocModel == emptyDocModel && not (null (show emptyDocModel)))
  check "docmodel: header/footer lookup by kind"
    (let r = noHdrFtr { hfHdrFirst = Just 3, hfFtrEven = Just 4 }
     in hfHeader r HFFirst == Just 3 && hfHeader r HFDefault == Nothing
        && hfFooter r HFEven == Just 4 && hfFooter r HFFirst == Nothing)
  check "docmodel: bounds match plan 5.4"
    (maxDocBlocks == 200000 && maxDocPages == 5000 && maxLinesPerPage == 2000
       && maxFloatsPerPage == 64 && maxFootnotesPerPage == 64 && maxStyleDepth == 32
       && maxTableNestDepth == 8 && maxShapeNestDepth == 16 && maxMathDepth == 32
       && maxFieldNestDepth == 16 && maxChartTicks == 200 && maxChartPoints == 10000
       && maxEmbeddedFonts == 16 && maxDocParts == 256 && maxDocFaces == 24)

------------------------------------------------------------------------------

-- A small document with text in every corner the walkers must reach.
img :: T.Text -> ImageRef
img p = ImageRef p Nothing ImgRaster noCrop 100000

runIn :: T.Text -> RunProps
runIn fam = defaultRunProps { rpFonts = RunFonts fam fam fam fam HintDefault }

parOf :: [Inline] -> Par
parOf is = Par defaultParProps (-1) Nothing defaultRunProps (Seq.fromList is) Seq.empty

sampleDoc :: DocModel
sampleDoc =
  let boxed = TextBox (Seq.singleton (BPar (parOf
                [ IRun (runIn "Inner") "in a box"
                , IObject (InlineObj defaultRunProps 10 10 (ObjImage (img "word/media/inner.png"))) ])))
              0 0 0 0 VaTop TdLrTb True
      drawing = Drawing 100 100
        [ Shape identityXfrm (SkGeom (GeomPreset "rect" []) (ShapeStyle (FillImage (img "word/media/fill.png")) Nothing) (Just boxed))
        , Shape identityXfrm (SkGroup identityXfrm
            [ Shape identityXfrm (SkPicture (img "word/media/pic.png") (ShapeStyle FillNone Nothing)) ]) ]
      float = FloatObj (FloatPos RelColumn (FpOffset 0)) (FloatPos RelParagraph (FpOffset 0))
                100 100 0 0 0 0 WrapTopBottom False 0 False True (ObjDrawing drawing)
      cell = Cell 0 1 1 TwAuto (CellMargins 0 0 0 0)
               (CellBorders noBorder noBorder noBorder noBorder noBorder noBorder)
               Nothing VaTop TdLrTb False
               (Seq.singleton (BPar (parOf [IRun (runIn "Cell") { rpBold = True } "cell"])))
      table = Table [100] TwAuto TblFixed AlLeft 0 0
                (Seq.singleton (Row (Seq.singleton cell) False False RhAuto 0 0))
      p0 = (parOf [ IRun (runIn "Body") "hello", IAnchor 0
                  , IObject (InlineObj defaultRunProps 5 5 (ObjImage (img "word/media/inline.png"))) ])
             { parOrd = 0, parFloats = Seq.singleton float
             , parList = Just (ListLabel "1." (runIn "Label") SuffixTab AlLeft 0) }
  in emptyDocModel
       { dmBlocks = Seq.fromList [BPar p0, BTable table]
       , dmSections = Seq.singleton (Section 0 2 defaultSectProps [])
       , dmHdrFtrs = IM.singleton 1 (Seq.singleton (BPar (parOf [IRun (runIn "Header") "head"])))
       , dmFootnotes = IM.singleton 2 (Seq.singleton (BPar (parOf [INoteMark (runIn "Note")])))
       , dmParCount = 2 }

walkTests :: (String -> Bool -> IO ()) -> IO ()
walkTests check = do
  let fams = map fkFamily (docFaceNeeds sampleDoc)
  check "docmodel: docFaceNeeds reaches body, list label, cell, header, note and text box"
    (all (`elem` fams) ["body", "label", "cell", "header", "note", "inner", "times new roman"])
  check "docmodel: docFaceNeeds is sorted, distinct and keeps style bits apart"
    (let ks = docFaceNeeds sampleDoc
     in ks == sort ks && FaceKey "cell" True False `elem` ks && FaceKey "cell" False False `notElem` ks)
  check "docmodel: docFaceNeeds is capped"
    (let many = emptyDocModel { dmBlocks = Seq.fromList
               [ BPar (parOf [IRun (runIn (T.pack ("F" ++ show i))) "x"]) | i <- [1 .. 400 :: Int] ] }
     in length (docFaceNeeds many) == maxDocFaceKeys)
  check "docmodel: storyImages finds inline, float, fill, group and text-box pictures"
    (sort (map imPart (storyImages (dmBlocks sampleDoc)))
       == sort ["word/media/inline.png", "word/media/fill.png", "word/media/pic.png", "word/media/inner.png"])
  check "docmodel: objectImages of a plain image and of a placeholder"
    (map imPart (objectImages (ObjImage (img "a.png"))) == ["a.png"]
       && null (objectImages (ObjPlaceholder "EMF picture")))
  check "docmodel: foldDoc counts every object once"
    (foldDoc (Visit (\a _ -> a) (\a _ -> a + 1)) (0 :: Int) sampleDoc == 3)

------------------------------------------------------------------------------

start0 :: PageStart
start0 = initialPageStart emptyDocModel

checkpointTests :: (String -> Bool -> IO ()) -> IO ()
checkpointTests check = do
  check "doclayout: the initial checkpoint is page 1 at the top of block 0"
    (psPage start0 == 1 && psSect start0 == 0 && psSectPage start0 == 1 && psFirstOfSect start0
       && psMode start0 == FlowNormal && psBlock start0 == 0 && psResume start0 == BCStart
       && psFootnotes start0 == emptyFootnoteState)
  check "doclayout: the initial page number honours pgNumType and the note starts"
    (let sp = defaultSectProps { spPgNum = PgNum (Just 7) NfLowerRoman }
         dm = emptyDocModel { dmSections = Seq.singleton (Section 0 0 sp [])
                            , dmFootnotePr = defaultFootnoteProps { npStart = 3 } }
         s = initialPageStart dm
     in psSectPage s == 7 && fsNextFoot (psFootnotes s) == 3 && fsNextEnd (psFootnotes s) == 1)

  -- Structural equality: equal cursors built separately are equal, and
  -- every field takes part.
  let a = start0 { psBlock = 4, psResume = BCPar 2 17 (IS.fromList [0, 3]) }
      a' = start0 { psBlock = 4, psResume = BCPar 2 17 (IS.fromList [3, 0]) }
  check "doclayout: PageStart equality is structural"
    (a == a' && show a == show a')
  check "doclayout: PageStart equality sees every field"
    (all (/= a)
       [ a { psPage = 2 }, a { psSect = 1 }, a { psSectPage = 9 }, a { psFirstOfSect = False }
       , a { psMode = FlowPendingBlank }, a { psBlock = 5 }, a { psParOrd = 1 }
       , a { psResume = BCPar 2 18 (IS.fromList [0, 3]) }
       , a { psResume = BCPar 2 17 (IS.fromList [0]) }
       , a { psFootnotes = emptyFootnoteState { fsNextFoot = 2 } }
       , a { psFootnotes = emptyFootnoteState { fsQueue = Seq.singleton (5, 1) } } ])
  check "doclayout: table cursors compare by row and by cell"
    (BCTable 3 (IM.fromList [(0, CCDone), (2, CCAt 1 BCStart)]) == BCTable 3 (IM.fromList [(2, CCAt 1 BCStart), (0, CCDone)])
       && BCTable 3 (IM.fromList [(0, CCDone)]) /= BCTable 3 (IM.fromList [(0, CCAt 0 BCStart)])
       && BCTable 3 IM.empty /= BCTable 4 IM.empty)

  -- The progress measure: each list is a legal sequence of positions, so
  -- its keys must be strictly increasing.
  let at b r = start0 { psBlock = b, psResume = r }
      rising name xs =
        let ks = map pageStartKey xs
        in check ("doclayout: progress rises: " ++ name) (and (zipWith (<) ks (drop 1 ks)))
  rising "through a paragraph"
    [ at 0 BCStart, at 0 (BCPar 0 40 IS.empty), at 0 (BCPar 0 95 IS.empty)
    , at 0 (BCPar 3 0 IS.empty), at 1 BCStart ]
  rising "a page that only places a float"
    [ at 2 (BCPar 1 5 IS.empty), at 2 (BCPar 1 5 (IS.singleton 0)), at 2 (BCPar 1 5 (IS.fromList [0, 1])) ]
  rising "consecutive page breaks, then content"
    [ (at 5 (BCPar 4 0 IS.empty)) { psMode = FlowPendingBreak 2 }
    , (at 5 (BCPar 4 0 IS.empty)) { psMode = FlowPendingBreak 1 }
    , (at 5 (BCPar 4 0 IS.empty)) { psMode = FlowPendingBreak 0 }
    , at 5 (BCPar 4 0 IS.empty) ]
  rising "a section's endnotes, a parity blank, then the next section"
    [ (at 9 BCStart) { psMode = FlowPendingBreak 0 }
    , (at 9 BCStart) { psMode = FlowEndnotes (EndnoteCursor 0 0 BCStart) }
    , (at 9 BCStart) { psMode = FlowEndnotes (EndnoteCursor 0 2 (BCPar 1 0 IS.empty)) }
    , (at 9 BCStart) { psMode = FlowEndnotes (EndnoteCursor 3 0 BCStart) }
    , (at 9 BCStart) { psMode = FlowPendingBlank }
    , at 9 BCStart ]
  let split cs = BCTable 2 (IM.fromList cs)
  rising "a row split across pages, then the next row"
    [ at 7 (BCTable 1 IM.empty), at 7 (BCTable 2 IM.empty)
    , at 7 (split [(0, CCAt 0 BCStart), (1, CCAt 0 (BCPar 0 30 IS.empty)), (3, CCAt 1 BCStart)])
    , at 7 (split [(0, CCAt 0 BCStart), (1, CCAt 2 BCStart), (3, CCAt 1 BCStart)])
    , at 7 (split [(0, CCAt 0 (BCPar 0 1 IS.empty)), (1, CCDone), (3, CCAt 1 BCStart)])
    , at 7 (split [(0, CCDone), (1, CCDone), (3, CCDone)])
    , at 7 (BCTable 3 IM.empty), at 8 BCStart ]
  rising "a nested table inside a split cell"
    [ at 7 (split [(0, CCAt 0 (BCTable 1 IM.empty))])
    , at 7 (split [(0, CCAt 0 (BCTable 1 (IM.singleton 0 (CCAt 0 (BCPar 0 9 IS.empty)))))])
    , at 7 (split [(0, CCAt 0 (BCTable 2 IM.empty))])
    , at 7 (split [(0, CCAt 1 BCStart)]) ]
  let fn done cont = (at 20 BCStart) { psFootnotes = emptyFootnoteState { fsDone = done, fsCont = cont } }
  rising "footnotes continuing after the body has ended"
    [ fn 4 Nothing
    , fn 4 (Just (NoteCont 11 5 0 (BCPar 0 60 IS.empty)))
    , fn 4 (Just (NoteCont 11 5 1 BCStart))
    , fn 5 Nothing
    , fn 5 (Just (NoteCont 12 6 0 (BCPar 0 3 IS.empty)))
    , fn 6 Nothing ]
  check "doclayout: body progress outranks the footnote backlog"
    (pageStartKey ((at 3 BCStart) { psFootnotes = emptyFootnoteState { fsDone = 9 } })
       < pageStartKey (at 4 BCStart))
  check "doclayout: a checkpoint does not advance to itself"
    (not (pageStartAdvances a a) && not (pageStartAdvances a a { psPage = psPage a + 1 }))
  check "doclayout: pageStartAdvances wants the next page number and more progress"
    (let b = a { psPage = psPage a + 1, psBlock = 5, psResume = BCStart }
     in pageStartAdvances a b && not (pageStartAdvances b a)
        && not (pageStartAdvances a b { psPage = psPage a + 2 })
        && not (pageStartAdvances a b { psPage = psPage a }))
  check "doclayout: page number, parity and counters are not progress"
    (pageStartKey a == pageStartKey a { psPage = 99, psSectPage = 4, psFirstOfSect = False, psParOrd = 8
                                      , psFootnotes = emptyFootnoteState { fsNextFoot = 30 } })

  -- Reading a checkpoint.
  let land = defaultSectProps { spPageW = twipsT 15840, spPageH = twipsT 12240, spTitlePg = True }
      dm2 = emptyDocModel { dmSections = Seq.fromList [Section 0 0 defaultSectProps [], Section 0 0 land []] }
  check "doclayout: pageStartSize reads the checkpoint's section"
    (pageStartSize dm2 start0 == (twipsT 12240, twipsT 15840)
       && pageStartSize dm2 start0 { psSect = 1 } == (twipsT 15840, twipsT 12240))
  check "doclayout: pageStartSize is total for a stale section index"
    (pageStartSize dm2 start0 { psSect = 77 } == (twipsT 15840, twipsT 12240)
       && pageStartSize dm2 start0 { psSect = -5 } == (twipsT 12240, twipsT 15840)
       && pageStartSize emptyDocModel { dmSections = Seq.empty } start0 == (twipsT 12240, twipsT 15840))
  let evenOdd = dm2 { dmSettings = defaultSettings { setEvenAndOdd = True } }
  check "doclayout: pageHFKind: first page only with a title page, even only when distinguished"
    (pageHFKind dm2 start0 == HFDefault
       && pageHFKind dm2 start0 { psSect = 1 } == HFFirst
       && pageHFKind dm2 start0 { psSect = 1, psFirstOfSect = False } == HFDefault
       && pageHFKind dm2 start0 { psSectPage = 2, psFirstOfSect = False } == HFDefault
       && pageHFKind evenOdd start0 { psSectPage = 2, psFirstOfSect = False } == HFEven
       && pageHFKind evenOdd start0 { psSectPage = 3, psFirstOfSect = False } == HFDefault
       && pageHFKind evenOdd start0 { psSect = 1, psSectPage = 2 } == HFFirst)

  -- The placeholder layout: one page, then the end; and the unfold's own
  -- safety net.
  let env = mkLayoutEnv emptyFaceTable sampleDoc
      (page, next) = layoutPage env sampleDoc (initialPageStart sampleDoc)
  check "doclayout: the placeholder layoutPage yields one page of the section's size"
    (next == Nothing && layPage page == 1 && (layW page, layH page) == (twipsT 12240, twipsT 15840)
       && bxW (layBodyBox page) == twipsT 9360 && null (pageItems page) && null (pageImages page))
  check "doclayout: the placeholder unfold terminates"
    (length (pageStarts env sampleDoc) == 1 && length (pageStarts env emptyDocModel) == 1)
  check "doclayout: layoutPage is total for a stale checkpoint"
    (let stale = start0 { psPage = 400, psSect = 12, psBlock = 9999
                        , psResume = BCTable 3 (IM.singleton 0 CCDone) }
         (pg, nx) = layoutPage env emptyDocModel stale
     in nx == Nothing && layPage pg == 400 && layW pg > 0)
  check "doclayout: pageStarts honours a page cap of one and of zero"
    (length (pageStarts env { leCaps = defaultLayoutCaps { lcMaxPages = 1 } } sampleDoc) == 1
       && length (pageStarts env { leCaps = defaultLayoutCaps { lcMaxPages = 0 } } sampleDoc) == 1)
  check "doclayout: header and footer heights default to zero"
    (hfHeights env 0 HFDefault == HFHeights 0 0 && hfHeights env 5 HFEven == HFHeights 0 0)
  check "doclayout: pageItems flattens frames in paint order"
    (let r n = ItRect (Box n 0 1 1) black
         pl = (emptyPageLayout start0 10 10)
                { layBehind = [r 1], layHeader = [r 2], layFooter = [r 3]
                , layBody = [ItFrame (Frame 0 0 1 Nothing) [r 4, ItFrame (Frame 0 0 0 Nothing) [r 5]], r 6]
                , layFootnotes = [r 7], layFront = [r 8] }
     in pageItems pl == map r [1 .. 8])
  check "doclayout: pageImages finds the pictures of placed objects, inside frames too"
    (let o = PlacedObj (Box 0 0 5 5) (ObjImage (img "word/media/x.png")) defaultRunProps
         pl = (emptyPageLayout start0 10 10) { layBody = [ItFrame (Frame 0 0 0 Nothing) [ItObject o]] }
     in map imPart (pageImages pl) == ["word/media/x.png"])

------------------------------------------------------------------------------

shapeTests :: (String -> Bool -> IO ()) -> IO ()
shapeTests check = do
  let rp = defaultRunProps                       -- 10 pt
      em = emSize rp
      runs = shapeRun emptyFaceTable rp "hello, world"
  check "textshape: emSize is 640 units per half-point, clamped to Word's range"
    (em == 12800 && emSize rp { rpSizeHp = 0 } == 1280 && emSize rp { rpSizeHp = maxBound } == halfPtsT 3276)
  check "textshape: quantEm rounds to nearest and is total"
    (quantEm 0.5 12800 == 6400 && quantEm 0.00004 12800 == 1 && quantEm 0.00003 12800 == 0
       && quantEm (0 / 0) 12800 == 0 && quantEm (1 / 0) 12800 == 0 && quantEm (-0.5) 12800 == -6400)
  check "textshape: the kerning gate needs a threshold the size reaches"
    (not (kernApplies rp) && kernApplies rp { rpKernHp = 20 } && kernApplies rp { rpKernHp = 2 }
       && not (kernApplies rp { rpKernHp = 28 }))
  check "textshape: with no faces every character is half an em"
    (measureRun emptyFaceTable rp "hello, world" == 12 * 6400
       && measureRun emptyFaceTable rp "" == 0 && null (shapeRun emptyFaceTable rp ""))
  check "textshape: shaped runs cover the text exactly, in order"
    (let covered = concat [ [grStart r .. grStart r + grLen r - 1] | r <- runs ]
     in covered == [0 .. 11] && all (\r -> grWidth r == sum (map sgAdv (grGlyphs r))) runs
        && all (\r -> sum (map sgChars (grGlyphs r)) == grLen r) runs
        && all (\r -> all ((>= 0) . sgAdv) (grGlyphs r)) runs)
  check "textshape: the tail of a run shapes like the tail of the whole"
    (measureRun emptyFaceTable rp "hello, " + measureRun emptyFaceTable rp "world"
       == measureRun emptyFaceTable rp "hello, world")
  check "textshape: itemise covers mixed-script text with adjacent items"
    (let its = itemise emptyFaceTable rp "ab\x4e2d\x6587 cd"
     in sum (map itLen its) == 7 && map itStart its == scanl (+) 0 (init (map itLen its))
        && all ((== noFace) . itFace) its)
  check "textshape: fallback metrics are positive and add up to an em"
    (let m = runMetrics emptyFaceTable rp
     in lmAscent m + lmDescent m == em && lmAscent m > lmDescent m && lmUlThick m >= 1 && lmStThick m >= 1)
  check "textshape: charSlot"
    (charSlot HintDefault 'a' == SlotAscii && charSlot HintDefault '\xe9' == SlotHAnsi
       && charSlot HintDefault '\x4e2d' == SlotEastAsia && charSlot HintDefault '\x05d0' == SlotCs
       && charSlot HintEastAsia '\x2014' == SlotEastAsia && charSlot HintDefault '\x2014' == SlotHAnsi)
  check "textshape: mkFaceKey normalises the family"
    (mkFaceKey "  Arial " True False == mkFaceKey "arial" True False
       && mkFaceKey "Arial" True False /= mkFaceKey "Arial" False False
       && runFaceKey rp { rpBold = True } SlotAscii == FaceKey "times new roman" True False)
  check "textshape: faceChain is empty (not an error) for an unknown key"
    (null (faceChain emptyFaceTable (mkFaceKey "Nope" False False)) && maybe True (const False) (lookupFace emptyFaceTable 3))

  let br = lineBreaks defaultBreakRules
      opps t = [ breakBefore (br t) i | i <- [0 .. T.length t] ]
  check "textshape: breaks: none at the start, mandatory at the end"
    (opps "ab" == [NoBreak, NoBreak, BreakMandatory] && opps "" == [NoBreak]
       && breaksLength (br "ab") == 2 && breaksLength (br "") == 0)
  check "textshape: breaks: after spaces, not before them"
    (opps "ab  cd" == [NoBreak, NoBreak, NoBreak, NoBreak, BreakAllowed, NoBreak, BreakMandatory])
  check "textshape: breaks: no-break space, non-breaking hyphen, combining marks"
    (opps "a\x00a0\&b" == [NoBreak, NoBreak, NoBreak, BreakMandatory]
       && opps "a\x2011\&b" == [NoBreak, NoBreak, NoBreak, BreakMandatory]
       && opps "e\x0301 x" == [NoBreak, NoBreak, NoBreak, BreakAllowed, BreakMandatory])
  check "textshape: breaks: after a hyphen, around an object, after a line separator"
    (opps "a-b" == [NoBreak, NoBreak, BreakAllowed, BreakMandatory]
       && opps (T.pack ['a', objectChar, 'b']) == [NoBreak, BreakAllowed, BreakAllowed, BreakMandatory]
       && opps "a\x2028\&b" == [NoBreak, NoBreak, BreakMandatory, BreakMandatory])
  check "textshape: breaks: between ideographs, with kinsoku"
    (opps "\x4e2d\x6587\x3002\x300c\x4e2d"
       == [NoBreak, BreakAllowed, NoBreak, BreakAllowed, NoBreak, BreakMandatory])
  check "textshape: breaks: out-of-range offsets are NoBreak"
    (breakBefore (br "abc") (-1) == NoBreak && breakBefore (br "abc") 9 == NoBreak)
  check "textshape: a document can switch kinsoku off or replace the sets"
    (let off = breakRulesFor defaultSettings { setNoteNoKinsoku = True }
         custom = breakRulesFor defaultSettings { setNoBreakBefore = "\x6587" }
     in breakBefore (lineBreaks off "\x6587\x3002") 1 == BreakAllowed
        && breakBefore (lineBreaks custom "\x4e2d\x6587") 1 == NoBreak
        && breakRulesFor defaultSettings == defaultBreakRules)

------------------------------------------------------------------------------

objectTests :: (String -> Bool -> IO ()) -> IO ()
objectTests check = do
  let chart = ChartIR Nothing [] [] Nothing defaultRunProps FillNone Nothing FillNone [] False
      math = MathIR False MjCenter defaultRunProps
               [ MFrac FracBar [MRun defaultMathStyle "a"] [MRun defaultMathStyle "bc"]
               , MPhantom False False [MRun defaultMathStyle "zzz"] ]
  check "docobject: emptyObj and placeholderObj keep the box they were given"
    (let e = emptyObj 300 (-5)
         p = placeholderObj nullTextKit defaultRunProps (ptsT 100) (ptsT 40) "EMF picture"
     in (orW e, orH e, orBase e) == (300, 0, 0) && null (orCmds e)
        && (orW p, orH p, orBase p) == (ptsT 100, ptsT 40, ptsT 40) && length (orCmds p) == 2
        && null (orCmds (placeholderObj nullTextKit defaultRunProps 0 (ptsT 40) "x")))
  check "docobject: nullTextKit measures half an em per character"
    (let e = tkMeasure nullTextKit defaultRunProps "abcd"
     in teW e == 4 * 6400 && teAsc e + teDesc e == 12800
        && teW (tkMeasure nullTextKit defaultRunProps "") == 0)
  check "chart: the placeholder renderChart returns exactly its box"
    (let r = renderChart nullTextKit chart (ptsT 200) (ptsT 120)
         z = renderChart nullTextKit chart (-4) 0
     in (orW r, orH r, orBase r) == (ptsT 200, ptsT 120, ptsT 120) && not (null (orNotes r))
        && (orW z, orH z) == (0, 0) && null (orCmds z))
  check "math: the placeholder layoutMath measures the equation's characters"
    (let r = layoutMath nullTextKit math (ptsT 400)
         e = layoutMath nullTextKit math { maBody = [] } 0
     in orW r == 4 * 6400 && orBase r <= orH r && orH r == 12800 && orW e == 0)
  check "math: the placeholder is bounded on deep nesting"
    (let deep = iterate (\n -> MBox [n]) (MRun defaultMathStyle "x") !! 500
     in orW (layoutMath nullTextKit math { maBody = [deep] } 0) == 0)
  check "docxdraw: the placeholder renderDrawing returns exactly its box"
    (let r = renderDrawing nullDrawEnv (Drawing 10 10 []) (ptsT 50) (ptsT 60)
     in (orW r, orH r, orBase r) == (ptsT 50, ptsT 60, ptsT 60))
