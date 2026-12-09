{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# OPTIONS_GHC -fno-omit-yields #-}
{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE OverloadedStrings #-}
-- | The typesetter of the graphical page view (plan 0043, workstream C): a
-- resolved document and a checkpoint in, one positioned page and the next
-- checkpoint out.
--
-- __The signatures of 'mkLayoutEnv', 'initialPageStart', 'layoutPage',
-- 'pageStarts' and 'pageStartsFrom' are a frozen contract__
-- (@docs\/plans\/completed\/0043-contracts.md@); the types they mention
-- live in "Cmedit.DocLayoutTypes" so the editor can hold them without
-- depending on this module's implementation. The other exports are the
-- painter's ("Cmedit.DocPaint") and the oracle's.
--
-- __One code path.__ Background pagination calls 'layoutPage' and keeps
-- only the checkpoint; a page job calls the very same function from the
-- stored checkpoint and keeps the layout. So pagination and painting cannot
-- drift, and a page job can validate its checkpoint against the next one.
--
-- __How a page is made.__ The page's section gives the page box, its
-- header and footer heights (memoised in 'leHdrFtr') give the body frame,
-- the footnotes left over from earlier pages go to the bottom of the first
-- column, and then the body flows: block by block ('flowBlocks'), each
-- paragraph line by line ('nextLine'), column by column, band by band (a
-- continuous section break part-way down the page closes one band of
-- columns and opens another). The flow stops when the page is full, at an
-- explicit break, or at a section boundary that starts a new page, and the
-- position it stopped at is the next checkpoint. Everything a page depends
-- on is in its checkpoint or derivable from the model, which is what lets a
-- page job start at any checkpoint.
--
-- __Lines.__ A paragraph's text from the resume point is turned into
-- /units/, one per character of the break text (Cmedit.TextShape's
-- convention: a tab is U+0009, a break U+2028, an object U+FFFC, a field or
-- note reference one letter), each carrying its quantised advance and the
-- glyphs it draws. Units are built lazily, so a page only ever shapes the
-- text it places plus a window of break analysis ahead of it, whatever the
-- paragraph's length. Fitting is a single pass with a tab-stop state
-- machine; placing is a second pass over the chosen units.
--
-- __Progress__ (plan §7) is guaranteed structurally: the first line or row
-- slice in an empty column is always placed, every line consumes at least
-- one cluster, and as a last line of defence a page whose successor would
-- not advance ends the document with a note.
module Cmedit.DocLayout
  ( mkLayoutEnv
  , initialPageStart
  , layoutPage
  , pageStarts
  , pageStartsFrom
    -- * For the painter
  , docTextKit
  , glyphRunCmds
  , layoutBox
  , autoColor
  ) where

import Data.Char (isDigit)
import Data.Foldable (toList)
import qualified Data.IntMap.Lazy as IML
import qualified Data.IntMap.Strict as IM
import qualified Data.IntSet as IS
import Data.List (foldl', sortOn)
import qualified Data.Map as M
import Data.Maybe (fromMaybe, isJust, mapMaybe)
import Data.Sequence (Seq)
import qualified Data.Sequence as Seq
import Data.Text (Text)
import qualified Data.Text as T

import Cmedit.DocLayoutFloat
import Cmedit.DocLayoutTable
import Cmedit.DocLayoutTypes
import Cmedit.DocModel
import Cmedit.DocObject (ObjResult(..), TextExtent(..), TextKit(..))
import Cmedit.Font (fontMatrix, glyphPath, glyphHinter)
import Cmedit.FontCore (Font(..))
import Data.Bits (testBit)
import Cmedit.Geom (Affine(..), Path, Pt(..), Rect(..), Seg(..), composeA, pathBounds, rectPath, scaleA, transformPath, translateA)
import Cmedit.MathLayout (layoutMath)
import Cmedit.Scene (Cmd(..), Color(..), FillRule(..), Glyph(..), GlyphHint(..), Paint(..), black, white)
import Cmedit.TextShape

------------------------------------------------------------------------------
-- Contexts

-- What every part of the layout reads.
data Cx = Cx
  { cxFT    :: !FaceTable
  , cxRules :: !BreakRules
  , cxDM    :: !DocModel
  , cxKit   :: TextKit
  , cxCaps  :: !LayoutCaps
  , cxTbl   :: IML.IntMap [(Twip64, Twip64)]
  }

mkCx :: LayoutEnv -> DocModel -> Cx
mkCx env dm = Cx
  { cxFT = leFaces env, cxRules = leBreaks env, cxDM = dm
  , cxKit = docTextKit (\_ _ -> -1) (leFaces env), cxCaps = leCaps env, cxTbl = leTables env }

-- How one story is being set: the body, a cell, a header, a note, a text
-- box.
data SCx = SCx
  { scBody    :: !Bool          -- ^ Page and column breaks are real; keep rules and footnotes apply.
  , scPage    :: !Int           -- ^ What a PAGE field prints.
  , scPageFmt :: !NumFmt
  , scFootFmt :: !NumFmt
  , scEndFmt  :: !NumFmt
  , scMark    :: !Text          -- ^ What a note's own mark prints.
  , scBg      :: !(Maybe Color) -- ^ What automatic text colour is resolved against.
  , scGrid    :: !Twip64        -- ^ Line pitch to snap to (0: none).
  , scSect    :: !Int
  , scDepth   :: !Int           -- ^ Table nesting (and text-box nesting) depth.
  , scInTable :: !Bool
  , scNoWrap  :: !Bool          -- ^ Lines are not wrapped (a no-wrap text box).
  , scRefs    :: !Bool          -- ^ Footnote references are set (the body and its tables).
  , scCellMarB :: !Twip64       -- ^ In a table cell: its bottom margin.
  }

storyCx :: DocModel -> Int -> Int -> SCx
storyCx dm sect page =
  let sp = sectAt dm sect
  in SCx { scBody = False, scPage = page, scPageFmt = pnFmt (spPgNum sp)
         , scFootFmt = npFmt (footProps dm sect), scEndFmt = npFmt (endProps dm sect)
         , scMark = T.empty, scBg = Nothing, scGrid = 0, scSect = sect, scDepth = 0
         , scInTable = False, scNoWrap = False, scRefs = False, scCellMarB = 0 }

sectAt :: DocModel -> Int -> SectProps
sectAt dm i =
  let secs = dmSections dm
  in maybe defaultSectProps secProps (Seq.lookup (max 0 (min (Seq.length secs - 1) i)) secs)

footProps, endProps :: DocModel -> Int -> NoteProps
footProps dm i = fromMaybe (dmFootnotePr dm) (spFootnotePr (sectAt dm i))
endProps dm i =
  let own = fromMaybe (dmEndnotePr dm) (spEndnotePr (sectAt dm i))
  in own { npPos = npPos (dmEndnotePr dm) }

------------------------------------------------------------------------------
-- The text kit (shared with the painter)

-- | The measure-and-draw callback object renderers get, built from a face
-- table and a glyph-key scheme ("Cmedit.DocPaint" passes
-- @faceGlyphKey@; the layout, which only measures, passes anything). Its
-- measurements are 'Cmedit.TextShape''s quantised advances, so an object's
-- text and the body's agree to the unit.
docTextKit :: (FaceId -> Int -> Int) -> FaceTable -> TextKit
docTextKit key ft = TextKit
  { tkMeasure = \rp t ->
      let lm = textMetrics ft rp t
      in TextExtent (measureRun ft rp t) (lmAscent lm) (lmDescent lm)
  , tkDraw = \rp (Pt x y) t ->
      let runs = shapeRun ft rp t
          col = fromMaybe black (rpColor rp)
          go _ [] = []
          go !x0 (gr : rest) =
            let (gs, _) = foldl' (\(acc, gx) g -> ((sgGid g, gx) : acc, gx + sgAdv g)) ([], x0) (grGlyphs gr)
                pos = [ (gid, twip64ToPt gx, y - twip64ToPt (grRise gr)) | (gid, gx) <- reverse gs ]
            in glyphRunCmds key ft (grFace gr) (twip64ToPt (grEm gr)) (grHScale gr) col pos
               ++ go (x0 + grWidth gr) rest
          glyphs = go (ptToTwip64 x) runs
          w = twip64ToPt (measureRun ft rp t)
          lm = textMetrics ft rp t
          deco = decoCmds (rpUnderline rp) (rpStrike rp) (fromMaybe col (rpUlColor rp)) col x y w lm
      in glyphs ++ deco
  , tkGlyphBox = \rp c ->
      case shapeRun ft rp (T.singleton c) of
        (gr : _) | (g : _) <- grGlyphs gr, Just f <- lookupFace ft (grFace gr) ->
          let em = twip64ToPt (grEm gr)
              m = composeA (scaleA em (-em)) (fontMatrix (dfFont f))
          in fmap (\(Rect a b cc d) -> Rect a (b - twip64ToPt (grRise gr)) cc (d - twip64ToPt (grRise gr)))
                  (pathBounds (transformPath m (glyphPath (dfFont f) (sgGid g))))
        _ -> Nothing }
  where
    decoCmds ul st ulc col x y w lm =
      let thick t = max 0.3 (twip64ToPt t)
          bar yy t c = [CFill (Affine 1 0 0 1 0 0) NonZero (PSolid c) (rectPath x (yy - thick t / 2) w (thick t))]
      in (if ul /= UlNone then bar (y + twip64ToPt (lmUlPos lm)) (lmUlThick lm) ulc else [])
         ++ (if st /= StrikeNone then bar (y - twip64ToPt (lmStPos lm)) (lmStThick lm) col else [])

-- The metrics of a piece of text: of its first glyph run, or of the run's
-- properties when it is empty.
textMetrics :: FaceTable -> RunProps -> Text -> LineMetrics
textMetrics ft rp t = case shapeRun ft rp (T.take 1 t) of
  (gr : _) -> grMetrics gr
  [] -> runMetrics ft rp

-- | Scene commands for glyphs of one face at one size: each glyph at its
-- origin (points, y-down), drawn from the face's outlines with its
-- synthetic bold (a second, slightly offset copy) and italic (a 12° shear)
-- when the face table says so, keyed by the given scheme. Nothing for a
-- face the table does not have.
glyphRunCmds :: (FaceId -> Int -> Int) -> FaceTable -> FaceId -> Double -> Int -> Color -> [(Int, Double, Double)] -> [Cmd]
glyphRunCmds key ft fid em hs col pos = case lookupFace ft fid of
  Nothing -> []
  Just f
    | null pos || em <= 0 -> []
    | otherwise ->
        let fnt = dfFont f
            sx = em * fromIntegral (max 1 hs) / 100
            shear = if dfSynthItalic f then Affine 1 0 0.21 1 0 0 else Affine 1 0 0 1 0 0
            base = composeA (scaleA sx (-em)) (composeA shear (fontMatrix fnt))
            one dx (gid, x, y) = GlyphH (composeA (translateA (x + dx) y) base) (key fid gid) (outline gid) (hint gid)
            -- hinted when the face has instructions and the glyph is drawn
            -- upright at a size it hints (the rasteriser decides)
            faceK = key fid 0
            hint gid | gid <= 0 || faceK < 0 = NoHint
                     | otherwise = HintBy faceK (glyphHinter fnt) gid
            -- Glyph 0 stands for a character the face lacks: its own
            -- .notdef outline, or a box when that is empty (Liberation and
            -- the URW fonts draw nothing there).
            outline gid
              | gid == 0, null (glyphPath fnt 0) = missingBox fnt
              | otherwise = glyphPath fnt gid
            copies = if dfSynthBold f then [0, em * 0.035] else [0]
            gl = [ one dx p | dx <- copies, p@(gid, _, _) <- pos, gid >= 0 ]
        in [CGlyphs (Affine 1 0 0 1 0 0) (PSolid col) gl | not (null gl)]

-- A hollow missing-glyph box in the font's units (y up), as wide as
-- 'missingGlyphEm' less a margin each side and 0.7 em tall: the outer
-- square one way round and the inner the other, so it fills non-zero.
missingBox :: Font -> Path
missingBox fnt =
  let Affine a _ _ _ _ _ = fontMatrix fnt
      upem = if a > 0 && not (isInfinite (1 / a)) then 1 / a else 1000
      w = missingGlyphEm fnt * upem
      x0 = 0.1 * w; x1 = 0.9 * w; y0 = 0; y1 = 0.7 * upem
      t = 0.06 * upem
  in [ MoveTo (Pt x0 y0), LineTo (Pt x1 y0), LineTo (Pt x1 y1), LineTo (Pt x0 y1), ClosePath
     , MoveTo (Pt (x0 + t) (y0 + t)), LineTo (Pt (x0 + t) (y1 - t)), LineTo (Pt (x1 - t) (y1 - t)), LineTo (Pt (x1 - t) (y0 + t)), ClosePath ]

-- | An automatic text colour over a background: black, or white over a dark
-- one.
autoColor :: Maybe Color -> Maybe Color -> Color
autoColor (Just c) _ = c
autoColor Nothing bg = case bg of
  Just (Color r g b a) | a > 0.5 && 0.2126 * r + 0.7152 * g + 0.0722 * b < 0.4 -> white
  _ -> black

------------------------------------------------------------------------------
-- Units: the break text of a paragraph, one per character

-- One glyph run of one inline, shared by the units it draws.
data RR = RR
  { rrKey  :: !Int            -- ^ Unique within the paragraph: groups units into placed runs.
  , rrFace :: !FaceId
  , rrEm   :: !Twip64
  , rrHS   :: !Int
  , rrRise :: !Twip64
  , rrMet  :: !LineMetrics
  , rrRp   :: !RunProps
  }

-- Glyphs a unit draws in one run, offsets relative to the unit's start.
data Piece = Piece !RR ![PlacedGlyph]

data UKind
  = KText
  | KSpace                    -- ^ U+0020: hangs at a line end, stretches when justified.
  | KSoftHyph
  | KTab !RunProps
  | KPTab !RunProps !PTab
  | KBreak !RunProps !BreakKind
  | KObj !InlineObj !Twip64 !Twip64 !Twip64   -- ^ Object, ascent, descent, the width an equation was measured against.
  | KField !RunProps !DynField !NumFmt        -- ^ NUMPAGES \/ SECTIONPAGES (the width is reserved).
  | KFoot !Int !Int                           -- ^ A footnote reference: note id, number (0: custom mark).

data U = U
  { uChar   :: !Char
  , uW      :: !Twip64
  , uInl    :: !Int
  , uOff    :: !Int
  , uStart  :: !Bool          -- ^ A cluster starts here (a line may break before it).
  , uKind   :: !UKind
  , uPieces :: ![Piece]
  , uAsc, uDesc, uGap :: !Twip64
  }

twipR :: Twip64 -> Twip64
twipR x = ((x + 32) `div` 64) * 64

isBreakU :: U -> Bool
isBreakU u = case uKind u of
  KBreak _ _ -> True
  _ -> False

isObjU :: U -> Bool
isObjU u = case uKind u of
  KObj {} -> True
  _ -> False

isHang :: U -> Bool
isHang u = case uKind u of
  KSpace -> True
  _ -> False

-- Shape a text into units (one per character), for inline @i@ starting at
-- character @off@ of it.
textUnits :: Cx -> Int -> RunProps -> Int -> Text -> [U]
textUnits cx i rp off txt = concat (zipWith runU [0 ..] (shapeRun (cxFT cx) rp txt))
  where
    chars = T.unpack txt
    runU :: Int -> GlyphRun -> [U]
    runU j gr =
      let rr = RR { rrKey = i * 4096 + j, rrFace = grFace gr, rrEm = grEm gr, rrHS = grHScale gr
                  , rrRise = grRise gr, rrMet = grMetrics gr, rrRp = rp }
          lm = grMetrics gr
          -- A raised or lowered (super/subscript) run is measured at the
          -- size it is drawn at, so it raises the line only by what really
          -- sticks out.
          scaled x = if grRise gr /= 0 then mulDivT x (grEm gr) (max 1 (emSize rp)) else x
          asc = scaled (lmAscent lm) + grRise gr
          desc = max 0 (scaled (lmDescent lm) - grRise gr)
          cs = take (grLen gr) (drop (grStart gr) chars)
          go _ [] _ = []
          go !c (ch : rest) gs =
            let (cl, gs') = span (\g -> sgChar g == c) gs
                srcOf g = if sgChars g > 0 then T.pack (take (sgChars g) (ch : rest)) else T.empty
                (pgs, w) = foldl' (\(acc, x) g -> (PlacedGlyph (sgGid g) x (sgAdv g) (srcOf g) : acc, x + sgAdv g)) ([], 0) cl
                kind | ch == ' ' = KSpace
                     | ch == '\x00ad' = KSoftHyph
                     | otherwise = KText
                u = U { uChar = ch, uW = w, uInl = i, uOff = off + c, uStart = not (null cl)
                      , uKind = kind, uPieces = [Piece rr (reverse pgs) | not (null cl)]
                      , uAsc = asc, uDesc = desc, uGap = lmLineGap lm }
            in u : go (c + 1) rest gs'
      in go (grStart gr) cs (grGlyphs gr)

-- One atomic unit drawing a whole text (a field, a note reference).
atomUnit :: Cx -> Int -> RunProps -> Char -> UKind -> Text -> U
atomUnit cx i rp ch kind txt =
  let runs = shapeRun (cxFT cx) rp txt
      lm = case runs of
        (gr : _) -> grMetrics gr
        [] -> runMetrics (cxFT cx) rp
      rise = case runs of
        (gr : _) -> grRise gr
        [] -> 0
      scaled x = case runs of
        (gr : _) | grRise gr /= 0 -> mulDivT x (grEm gr) (max 1 (emSize rp))
        _ -> x
      mk (x0, acc) (j, gr) =
        let rr = RR { rrKey = i * 4096 + j, rrFace = grFace gr, rrEm = grEm gr, rrHS = grHScale gr
                    , rrRise = grRise gr, rrMet = grMetrics gr, rrRp = rp }
            src = T.unpack (T.take (grLen gr) (T.drop (grStart gr) txt))
            (pgs, x1, _) = foldl' (\(a, x, s) g ->
                                     let (now, later) = splitAt (sgChars g) s
                                     in (PlacedGlyph (sgGid g) x (sgAdv g) (T.pack now) : a, x + sgAdv g, later))
                                  ([], x0, src) (grGlyphs gr)
        in (x1, Piece rr (reverse pgs) : acc)
      (w, pieces) = foldl' mk (0, []) (zip [0 ..] runs)
  in U { uChar = ch, uW = w, uInl = i, uOff = 0, uStart = True, uKind = kind
       , uPieces = reverse pieces
       , uAsc = scaled (lmAscent lm) + rise, uDesc = max 0 (scaled (lmDescent lm) - rise), uGap = lmLineGap lm }

-- A unit that draws nothing but sets a line's height.
blankUnit :: Cx -> Int -> RunProps -> Char -> Twip64 -> UKind -> U
blankUnit cx i rp ch w kind =
  let lm = runMetrics (cxFT cx) rp
  in U { uChar = ch, uW = w, uInl = i, uOff = 0, uStart = True, uKind = kind, uPieces = []
       , uAsc = lmAscent lm, uDesc = lmDescent lm, uGap = lmLineGap lm }

-- The units of a paragraph from inline @i0@, character @off0@ on, lazily,
-- with the footnote counter at its value there. Returns the units.
parUnits :: Cx -> SCx -> Twip64 -> Par -> Int -> Int -> Int -> [U]
parUnits cx sc colW p i0 off0 counter0 = go i0 off0 counter0
  where
    inls = parInlines p
    n = Seq.length inls
    go !i !off !ctr
      | i >= n = []
      | otherwise = case Seq.index inls i of
          IRun rp t ->
            let t' = if off > 0 then T.drop off t else t
            in if T.null t' then go (i + 1) 0 ctr else textUnits cx i rp off t' ++ go (i + 1) 0 ctr
          ITab rp -> blankUnit cx i rp '\t' 0 (KTab rp) : go (i + 1) 0 ctr
          IPTab rp pt -> blankUnit cx i rp '\t' 0 (KPTab rp pt) : go (i + 1) 0 ctr
          IBreak rp k ->
            let k' = if scBody sc then k else case k of
                  BrLine c -> BrLine c
                  _ -> BrLine ClearNone
            in blankUnit cx i rp '\x2028' 0 (KBreak rp k') : go (i + 1) 0 ctr
          IField rp fld mfmt cached -> case fld of
            FldPage ->
              let fmt = fromMaybe (scPageFmt sc) mfmt
              in atomUnit cx i rp inlineLetter KText (formatNumber fmt (scPage sc)) : go (i + 1) 0 ctr
            _ ->
              let fmt = fromMaybe NfDecimal mfmt
                  shown = if T.null cached || not (T.all isDigit (T.strip cached)) then "999" else T.strip cached
                  u = atomUnit cx i rp inlineLetter (KField rp fld fmt) shown
              in u { uPieces = [] } : go (i + 1) 0 ctr
          IObject io ->
            let rise = rpPosition (ioProps io)
                (w, asc, desc, avail) = case ioObject io of
                  ObjMath m ->
                    let r = layoutMath (cxKit cx) m colW
                    in (orW r, orBase r, max 0 (orH r - orBase r), colW)
                  _ -> (max 0 (ioW io), max 0 (ioH io), 0, 0)
                lm = runMetrics (cxFT cx) (ioProps io)
                u = U { uChar = objectChar, uW = w, uInl = i, uOff = 0, uStart = True
                      , uKind = KObj io asc desc avail, uPieces = []
                      , uAsc = asc + rise, uDesc = max 0 (desc - rise), uGap = 0 }
            in (if asc + desc <= 0 then u { uAsc = lmAscent lm, uDesc = lmDescent lm } else u) : go (i + 1) 0 ctr
          IFootnoteRef rp nid mark
            | scRefs sc ->
                let (txt, num, ctr') = case mark of
                      Just m -> (m, 0, ctr)
                      Nothing -> (formatNumber (scFootFmt sc) ctr, ctr, ctr + 1)
                in atomUnit cx i rp inlineLetter (KFoot nid num) txt : go (i + 1) 0 ctr'
            | otherwise -> go (i + 1) 0 ctr
          IEndnoteRef rp _ num mark ->
            let txt = fromMaybe (formatNumber (scEndFmt sc) num) mark
            in atomUnit cx i rp inlineLetter KText txt : go (i + 1) 0 ctr
          INoteMark rp -> atomUnit cx i rp inlineLetter KText (scMark sc) : go (i + 1) 0 ctr
          IAnchor _ -> go (i + 1) 0 ctr

------------------------------------------------------------------------------
-- Break windows

-- The break analysis of a stretch of a paragraph's units, from a line start.
-- 'lineBreaks' may be called on the text from any line start on, so a long
-- paragraph is analysed a window at a time; offsets at or past 'wLim' are
-- not trusted unless the window reached the paragraph's end.
data Win = Win
  { wBase :: !Int
  , wArr  :: !Breaks
  , wLim  :: !Int
  , wFull :: !Bool
  }

winSize :: Int
winSize = 8192

mkWin :: BreakRules -> Int -> [U] -> Win
mkWin rules s us =
  let (taken, rest) = splitAt winSize us
      n = length taken
      full = null rest
  in Win s (lineBreaks rules (T.pack (map uChar taken))) (if full then s + n else s + n - 64) full

classAt :: Win -> Int -> BreakOpp
classAt w off = breakBefore (wArr w) (off - wBase w)

------------------------------------------------------------------------------
-- Tab stops and the line's x state

-- What a line's tabs resolve against, in column-relative units.
data TabCx = TabCx
  { tcStops   :: ![TabStop]
  , tcDefault :: !Twip64
  , tcImplicit :: !(Maybe Twip64)   -- ^ A hanging indent acts as a stop on the first line.
  , tcLeft    :: !Twip64           -- ^ The line's left edge (indent).
  , tcRight   :: !Twip64           -- ^ The line's right edge.
  , tcMarginL :: !Twip64           -- ^ The column's left edge (0) and right edge, for absolute tabs.
  , tcMarginR :: !Twip64
  }

data Pend = PNone | PRight !Twip64 | PCenter !Twip64 | PDec !Twip64

-- Where the text since the last tab starts and how wide it is.
data XSt = XSt
  { xsBase :: !Twip64
  , xsPend :: !Pend
  , xsSeg  :: !Twip64
  , xsDec  :: !Twip64           -- ^ Width before the decimal point (-1 before one is seen).
  }

xStart :: Twip64 -> XSt
xStart x = XSt x PNone 0 (-1)

segStart :: XSt -> Twip64
segStart (XSt b p s d) = case p of
  PNone -> b
  PRight t -> max b (t - s)
  PCenter t -> max b (t - s `div` 2)
  PDec t -> max b (t - (if d < 0 then s else d))

xEnd :: XSt -> Twip64
xEnd st = segStart st + xsSeg st

-- The next stop after a position: the paragraph's custom stops, the
-- implicit hanging stop, then the default grid beyond the last custom stop.
-- Never past the right edge.
nextStop :: TabCx -> Twip64 -> (TabKind, Twip64, TabLeader)
nextStop tc x =
  let custom = [ s | s <- tcStops tc, tsKind s /= TabBar, tsPos s > x ]
      implicitS = [ TabStop p TabLeft LeaderNone | Just p <- [tcImplicit tc], p > x ]
      cands = sortOn tsPos (custom ++ implicitS)
      lastCustom = foldl' max 0 (map tsPos (tcStops tc))
      d = max 1 (tcDefault tc)
      from = max x lastCustom
      dflt = (from `div` d + 1) * d
  in case cands of
       (s : _) | tsPos s <= max (tcRight tc) (tsPos s) -> clampR (tsKind s, tsPos s, tsLeader s)
       _ -> clampR (TabLeft, dflt, LeaderNone)
  where
    clampR (k, p, l)
      | p > tcRight tc && x < tcRight tc = (TabLeft, tcRight tc, l)
      | p > tcRight tc = (TabLeft, x, l)
      | otherwise = (k, p, l)

ptabStop :: TabCx -> Twip64 -> PTab -> (TabKind, Twip64, TabLeader)
ptabStop tc x pt =
  let (l, r) = case ptRel pt of
        PTabMargin -> (tcMarginL tc, tcMarginR tc)
        PTabIndent -> (tcLeft tc, tcRight tc)
      (k, p) = case ptAlign pt of
        AlCenter -> (TabCenter, (l + r) `div` 2)
        AlRight -> (TabRight, r)
        _ -> (TabLeft, l)
  in (k, max x p, ptLeader pt)

-- Apply a tab of a kind at a stop to the state.
applyTab :: (TabKind, Twip64, TabLeader) -> XSt -> XSt
applyTab (k, p, _) st =
  let e = xEnd st
  in case k of
       TabRight -> XSt e (PRight p) 0 (-1)
       TabCenter -> XSt e (PCenter p) 0 (-1)
       TabDecimal -> XSt e (PDec p) 0 (-1)
       _ -> XSt (max e p) PNone 0 (-1)

tabOf :: TabCx -> XSt -> U -> Maybe (TabKind, Twip64, TabLeader)
tabOf tc st u = case uKind u of
  KTab _ -> Just (nextStop tc (xEnd st))
  KPTab _ pt -> Just (ptabStop tc (xEnd st) pt)
  _ -> Nothing

addU :: TabCx -> XSt -> U -> XSt
addU tc st u = case tabOf tc st u of
  Just t -> applyTab t st
  Nothing ->
    let dec = case xsPend st of
          PDec _ | xsDec st < 0 && (uChar u == '.' || uChar u == ',') -> xsSeg st
          _ -> xsDec st
    in st { xsSeg = xsSeg st + uW u, xsDec = dec }

------------------------------------------------------------------------------
-- Fitting a line

data LEnd
  = LWrap             -- ^ Broken at an opportunity (or forced at an overlong word).
  | LPar              -- ^ The paragraph's text ended.
  | LBreak !BreakKind -- ^ Ended by a break character (included in the line).

data Fit = Fit
  { ftCount :: !Int
  , ftNat   :: !Twip64           -- ^ Where the text ends, trailing spaces excluded (column-relative).
  , ftEnd   :: !LEnd
  , ftHyph  :: !(Maybe U)        -- ^ Broken after this soft hyphen: draw a hyphen.
  }

fitLine :: Cx -> TabCx -> Bool -> Bool -> XSt -> Win -> Int -> [U] -> Fit
fitLine cx tc noWrap shrink st0 win s us0 = go 0 st0 (xEnd st0) Nothing False Nothing 0 0 us0
  where
    xR = tcRight tc
    -- spIn: the width of the spaces between words since the last tab, which
    -- a justified line may shrink by up to a quarter, as Word and
    -- LibreOffice do (measured on the oracle corpus: lines needing 23% of
    -- shrink were set); spPend: spaces since the last word, not yet
    -- between two words.
    go :: Int -> XSt -> Twip64 -> Maybe (Int, Twip64, Maybe U) -> Bool -> Maybe U -> Twip64 -> Twip64 -> [U] -> Fit
    go !k !st !xnt cand forcing prev !spIn !spPend us = case us of
      [] -> case prev of
        Just p | KBreak _ bk <- uKind p -> Fit k xnt (LBreak bk) Nothing
        _ -> Fit k xnt LPar Nothing
      (u : rest) ->
        let off = s + k
            cls = if k == 0 then NoBreak else classAt win off
            untrusted = k > 0 && not (wFull win) && off >= wLim win
            step forcing' =
                let cand' = if k > 0 && cls == BreakAllowed && uStart u
                              then Just (k, xnt + hyphW prev, softPrev prev) else cand
                    isTab = isJust (tabOf tc st u)
                    st' = addU tc st u
                    xnt' = if isHang u then xnt else xEnd st'
                    (spIn', spPend')
                      | isTab = (0, 0)
                      | isHang u = (spIn, spPend + uW u)
                      | otherwise = (spIn + spPend, 0)
                    allowance = if shrink then spIn' `div` 4 else 0
                    over = not noWrap && not (isHang u) && xnt' - allowance > xR && (uW u > 0 || isTab)
                in if over && not forcing'
                     then case cand' of
                       Just c@(ck, _, _) | ck > 0 -> fromCand c
                       _ | k == 0 -> go 1 st' xnt' cand' True (Just u) spIn' spPend' rest
                         | uStart u -> Fit k xnt LWrap Nothing
                         | otherwise -> go (k + 1) st' xnt' cand' True (Just u) spIn' spPend' rest
                     else go (k + 1) st' xnt' cand' forcing' (Just u) spIn' spPend' rest
        in case () of
          _ | k > 0, cls == BreakMandatory -> Fit k xnt (endBy prev) Nothing
            | k > 0, Just p <- prev, KBreak _ bk <- uKind p -> Fit k xnt (LBreak bk) Nothing
            | untrusted, Just c <- cand -> fromCand c
            -- Past the trusted window with no opportunity: break at the next
            -- cluster start, never inside a cluster.
            | untrusted && uStart u -> Fit k xnt LWrap Nothing
            -- A line that is not wrapped (a no-wrap text box) is cut at
            -- 'maxNoWrapUnits' characters; the caller drops the rest of it.
            | noWrap && k >= maxNoWrapUnits && uStart u -> Fit k xnt LWrap Nothing
            | forcing && uStart u -> Fit k xnt LWrap Nothing
            | otherwise -> step (forcing || untrusted)
    fromCand (c, x, h) = Fit c x LWrap h
    endBy prev = case prev of
      Just p | KBreak _ bk <- uKind p -> LBreak bk
      _ -> LBreak (BrLine ClearNone)
    softPrev prev = case prev of
      Just p | KSoftHyph <- uKind p -> Just p
      _ -> Nothing
    hyphW prev = case softPrev prev of
      Just p -> hyphenWidth cx p
      Nothing -> 0

-- | Characters one unwrapped line (a @wrap="none"@ text box) may set; past
-- it the line is cut with a note. Body lines are bounded by the page
-- instead.
maxNoWrapUnits :: Int
maxNoWrapUnits = 1000

-- | Characters of text one text box may set, all of its paragraphs
-- together; past it the box's text is cut with a note.
maxBoxChars :: Int
maxBoxChars = 20000

hyphenRp :: U -> RunProps
hyphenRp u = case uPieces u of
  (Piece rr _ : _) -> rrRp rr
  [] -> defaultRunProps

hyphenWidth :: Cx -> U -> Twip64
hyphenWidth cx u = measureRun (cxFT cx) (hyphenRp u) "-"

------------------------------------------------------------------------------
-- A paragraph, line by line

-- The state of a paragraph between lines.
data PSt = PSt
  { pUnits   :: [U]
  , pOff     :: !Int
  , pWin     :: Win
  , pFirst   :: !Bool        -- ^ The next line is the paragraph's first (indent, label).
  , pDone    :: !Bool        -- ^ Nothing is left, not even the mark's line.
  , pCounter :: !Int         -- ^ The footnote counter after what has been set.
  , pInl     :: !Int         -- ^ The resume position of the next line.
  , pChr     :: !Int
  }

mkPSt :: Cx -> SCx -> Twip64 -> Par -> Int -> Int -> Bool -> Int -> PSt
mkPSt cx sc colW p i off first ctr =
  let us = parUnits cx sc colW p i off ctr
  in PSt { pUnits = us, pOff = 0, pWin = mkWin (cxRules cx) 0 us, pFirst = first, pDone = False
         , pCounter = ctr, pInl = i, pChr = off }

-- One laid-out line.
data Line = Line
  { lnH      :: !Twip64        -- ^ Accounted height (spacing rule, grid, floor).
  , lnItems  :: [Item]         -- ^ Lazy: a look-ahead line is never drawn.
  , lnEnd    :: !LEnd
  , lnRefs   :: ![(Int, Int)]  -- ^ Footnotes referenced on the line (id, number).
  , lnNext   :: PSt
  , lnLast   :: !Bool          -- ^ The paragraph is complete after it.
  , lnWidthL, lnWidthR :: !Twip64  -- ^ The interval it was set in (column-relative).
  , lnExtra  :: !Twip64        -- ^ What the line rule added below the text.
  , lnTrunc  :: !Bool          -- ^ An unwrapped line cut at 'maxNoWrapUnits'.
  }

-- The inline position a unit list resumes at.
posOf :: Par -> [U] -> (Int, Int)
posOf p us = case us of
  (u : _) -> (uInl u, uOff u)
  [] -> (Seq.length (parInlines p), 0)

-- Indents of a paragraph (column-relative): left, right, first-line extra.
indents :: Par -> (Twip64, Twip64, Twip64)
indents p = let pp = parProps p in (ppIndLeft pp, ppIndRight pp, ppIndFirst pp)

-- The line's natural vertical metrics: (ascent, descent, gap).
lineMetricsOf :: Cx -> Par -> Bool -> [U] -> Maybe ListLabel -> (Twip64, Twip64, Twip64)
lineMetricsOf cx p withMark us lbl =
  let mk = runMetrics (cxFT cx) (parMark p)
      -- The mark sets the height of an empty line only (LibreOffice; Word
      -- also lets a larger mark raise a paragraph's last line).
      fromMark = [(lmAscent mk, lmDescent mk, lmLineGap mk) | null us || (withMark && null fromUs)]
      fromLbl = case lbl of
        Just l -> let lm = runMetrics (cxFT cx) (llProps l) in [(lmAscent lm, lmDescent lm, lmLineGap lm)]
        Nothing -> []
      fromUs = [ (uAsc u, uDesc u, uGap u) | u <- us, uStart u ]
      allM = fromMark ++ fromLbl ++ fromUs
      mx f = foldl' max 0 (map f allM)
  in (mx (\(a, _, _) -> a), mx (\(_, d, _) -> d), mx (\(_, _, g) -> g))

-- Height and baseline offset of a line from its metrics, the paragraph's
-- line rule and the grid. The extra of a taller rule goes below the text.
lineBox :: SCx -> Par -> (Twip64, Twip64, Twip64) -> (Twip64, Twip64, Twip64) -> (Twip64, Twip64)
lineBox sc p (asc0, desc0, gap0) (tasc, tdesc, tgap) =
  let -- Line metrics are kept in whole twips, and a proportional rule is
      -- truncated to a whole twip: what Word and LibreOffice do (Liberation
      -- Serif 11 pt at 1.15 lines is 14.5 pt, not 14.546).
      twip x = ((x + 32) `div` 64) * 64
      asc = twip asc0; desc = twip desc0; gap = twip gap0
      natural = asc + desc + gap
      pp = parProps p
      h0 = case ppLine pp of
        -- A proportional rule scales the text's height, not an object's
        -- (a tall inline picture gets no extra room below it).
        LineAuto f ->
          let textNat = twip tasc + twip tdesc + twip tgap
              scaledText = ((textNat `div` 64) * fromIntegral (max 1 (min 31680 f)) `div` 240) * 64
          in natural + (scaledText - textNat)
        LineExact x -> max 0 x
        LineAtLeast x -> max natural x
      pitch = scGrid sc
      snap = pitch > 0 && ppSnapToGrid pp && not (isExact (ppLine pp))
      h1 = if snap then ((h0 + pitch - 1) `div` pitch) * pitch else h0
      h = max twip64PerPt h1
      -- The baseline sits the gap and the ascent below the top; a
      -- proportional rule's extra goes below the text (LibreOffice's model;
      -- the oracle).
      -- An at-least rule's extra goes above the text; an exact rule's
      -- difference is shared out in proportion to the ascent (both measured
      -- against LibreOffice).
      base0 = case ppLine pp of
        LineExact _ | natural > 0 -> gap + asc + mulDivT (h0 - natural) asc natural
        LineAtLeast _ -> gap + asc + (h0 - natural)
        _ -> gap + asc
      base = if snap then (h1 - h0) `div` 2 + base0 else base0
  in (h, base)
  where isExact l = case l of
          LineExact _ -> True
          _ -> False

-- Lay out the paragraph's next line at page y, in the column whose left
-- edge is at page x @colX@, with the line's usable interval (column-relative,
-- before indents). 'Nothing' once the paragraph is complete.
nextLine :: Cx -> SCx -> Par -> Twip64 -> Twip64 -> (Twip64, Twip64) -> Twip64 -> PSt -> Maybe Line
nextLine cx sc p colX colW (il, ir) y ps
  | pDone ps = Nothing
  | otherwise =
      let pp = parProps p
          (indL, indR, indF) = indents p
          first = pFirst ps
          left = max il indL
          right0 = min ir (colW - indR)
          right = max (left + 1) right0
          startX = left + (if first then indF else 0)
          lbl = if first then parList p else Nothing
          tc = TabCx { tcStops = ppTabs pp, tcDefault = setDefaultTab (dmSettings (cxDM cx))
                     , tcImplicit = if first && indF < 0 then Just indL else Nothing
                     , tcLeft = left, tcRight = right, tcMarginL = 0, tcMarginR = colW }
          -- The list label: its glyphs, where it starts, where text begins.
          (lblUnits, lblX, textX) = case lbl of
            Nothing -> ([], startX, startX)
            Just l ->
              let lu = if T.null (llText l) then [] else [atomUnit cx (-1) (llProps l) 'x' KText (llText l)]
                  lw = sum (map uW lu)
                  lx = case llAlign l of
                    AlRight -> startX - lw
                    AlCenter -> startX - lw `div` 2
                    _ -> startX
                  e = lx + lw
                  tx = case llSuffix l of
                    SuffixTab -> let (_, s, _) = nextStop tc e in max e s
                    SuffixSpace -> e + measureRun (cxFT cx) (llProps l) " "
                    SuffixNothing -> e
              in (lu, lx, tx)
          win0 = if not (wFull (pWin ps)) && pOff ps >= wBase (pWin ps) + winSize `div` 2
                   then mkWin (cxRules cx) (pOff ps) (pUnits ps) else pWin ps
          st0 = xStart textX
          -- Word 2013+ layout (compatibility mode 15) only; LibreOffice
          -- does the same (measured: a mode-14 copy of a justified page sets
          -- one more line).
          shrinkOK = (ppAlign pp == AlBoth || ppAlign pp == AlDistribute) && setCompatMode (dmSettings (cxDM cx)) >= 15
          fit = fitLine cx tc (scNoWrap sc) shrinkOK st0 win0 (pOff ps) (pUnits ps)
          (lineUs, restUs0) = splitAt (ftCount fit) (pUnits ps)
          -- An unwrapped line cut at its cap skips to its next break.
          truncated = scNoWrap sc && ftCount fit >= maxNoWrapUnits && case ftEnd fit of
            LWrap -> True
            _ -> False
          restUs = if truncated then dropWhile (not . isBreakU) restUs0 else restUs0
          endsPar = null restUs && case ftEnd fit of
            LBreak (BrLine _) -> False
            -- A column break that ends its paragraph takes the mark to the
            -- next column (LibreOffice; a page break leaves it behind unless
            -- the compatibility flag says otherwise).
            LBreak BrColumn -> not (scBody sc)
            LBreak _ -> not (setSplitPgBreakAndParaMark (dmSettings (cxDM cx))) || not (scBody sc)
            _ -> True
          markLine = null (pUnits ps)
          lastLine = endsPar || markLine
          (asc, desc, gap) = lineMetricsOf cx p lastLine lineUs lbl
          textUs = [ u | u <- lineUs, not (isObjU u) ]
          textM = lineMetricsOf cx p (lastLine || null textUs) textUs lbl
          (h, baseOff) = lineBox sc p (asc, desc, gap) textM
          refs = [ (nid, num) | u <- lineUs, KFoot nid num <- [uKind u] ]
          ctr' = foldl' (\c (_, num) -> if num > 0 then max c (num + 1) else c) (pCounter ps) refs
          (ni, nc) = posOf p restUs
          ps' = ps { pUnits = restUs, pOff = pOff ps + ftCount fit, pWin = win0, pFirst = False
                   , pDone = lastLine, pCounter = ctr', pInl = ni, pChr = nc }
          justify = case ppAlign pp of
            AlDistribute -> True
            AlBoth -> not lastLine && not (endsWithBreak && setDoNotExpandShiftReturn (dmSettings (cxDM cx)))
                      && not (scNoWrap sc)
            _ -> False
          endsWithBreak = case ftEnd fit of
            LBreak _ -> True
            _ -> False
          items = buildLine cx sc p tc colX y h baseOff (left, right) st0 lineUs (ftNat fit) (ftHyph fit)
                            (justify && not (isJust mathJc)) lineAlign (lblUnits, lblX)
          -- A display equation is placed by its own justification.
          mathJc = case [ maJc m | u <- lineUs, KObj io _ _ _ <- [uKind u], ObjMath m <- [ioObject io], maDisplay m ] of
            (j : _) -> Just j
            [] -> Nothing
          lineAlign = case mathJc of
            Just MjLeft -> AlLeft
            Just MjRight -> AlRight
            Just _ -> AlCenter
            Nothing -> ppAlign pp
      in Just Line { lnH = h, lnItems = items, lnEnd = ftEnd fit, lnRefs = refs, lnNext = ps'
                   , lnLast = lastLine, lnWidthL = left, lnWidthR = right
                   , lnExtra = max 0 (h - baseOff - twipR desc), lnTrunc = truncated }

-- A unit placed on the line: its x (column-relative) and width.
data PU = PU !U !Twip64 !Twip64

-- Place a line's units and turn them into items.
buildLine :: Cx -> SCx -> Par -> TabCx -> Twip64 -> Twip64 -> Twip64 -> Twip64 -> (Twip64, Twip64)
          -> XSt -> [U] -> Twip64 -> Maybe U -> Bool -> Align -> ([U], Twip64) -> [Item]
buildLine cx sc p tc colX top h baseOff (_, right) st0 us natEnd hyph justify align (lblUs, lblX) =
  let -- Justification: extra width for the stretchable units after the last tab.
      lastTab = foldl' (\acc (k, u) -> if isTabU u then k else acc) (-1) (zip [0 :: Int ..] us)
      trailing = length (takeWhile isHang (reverse us))
      nUs = length us
      natEnd' = natEnd
      slackRaw = right - natEnd'
      slack = max 0 slackRaw
      shrinkBy = if (align == AlBoth || align == AlDistribute) && slackRaw < 0 && setCompatMode (dmSettings (cxDM cx)) >= 15
                   then slackRaw else 0
      eligible = [ k | (k, u) <- zip [0 ..] us, k > lastTab, k < nUs - trailing
                     , if align == AlDistribute && not (any isHang (drop (lastTab + 1) us)) && shrinkBy == 0
                         then uStart u && k < nUs - trailing - 1 else isHang u ]
      nE = length eligible
      spread amount = let (q, r) = amount `quotRem` fromIntegral nE
                      in IM.fromList [ (k, q + (if j < abs r then signum r else 0)) | (j, k) <- zip [0 ..] eligible ]
      extraMap | nE > 0 && shrinkBy < 0 = spread shrinkBy
               | justify && nE > 0 && slack > 0 = spread slack
               | otherwise = IM.empty
      shift = case align of
        AlCenter -> max 0 ((right - natEnd') `div` 2) `min` slack
        AlRight -> slack
        _ -> 0
      -- Second pass: positions, segment by segment.
      placed :: ([PU], [(Twip64, Twip64, TabLeader, RunProps)])
      placed = go st0 [] [] [] Nothing (zip [0 ..] us)
      go :: XSt -> [(Int, U)] -> [PU] -> [(Twip64, Twip64, TabLeader, RunProps)] -> Maybe (Twip64, TabLeader, RunProps)
         -> [(Int, U)] -> ([PU], [(Twip64, Twip64, TabLeader, RunProps)])
      go st seg acc lead pendLead rest = case rest of
        [] -> let (acc', lead', _) = flush st seg acc lead pendLead in (reverse acc', reverse lead')
        ((k, u) : more) -> case tabOf tc st u of
          Just t@(_, _, ldr) ->
            let (acc', lead', e) = flush st seg acc lead pendLead
                stE = st { xsBase = e, xsPend = PNone, xsSeg = 0, xsDec = -1 }
                st' = applyTab t stE
                tabRp = case uKind u of
                  KTab rp -> rp
                  KPTab rp _ -> rp
                  _ -> defaultRunProps
                tabW = case xsPend st' of
                  PNone -> xsBase st' - e
                  _ -> 0
                acc'' = PU u e tabW : acc'
                lead'' = case xsPend st' of
                  PNone | ldr /= LeaderNone && tabW > 0 -> (e, e + tabW, ldr, tabRp) : lead'
                  _ -> lead'
                pend' = case xsPend st' of
                  PNone -> Nothing
                  _ -> Just (e, ldr, tabRp)
            in go st' { xsBase = xsBase st' } [] acc'' lead'' pend' more
          Nothing -> go (addU tc st u) ((k, u) : seg) acc lead pendLead more
      -- Lay a finished segment out from where its tab puts it.
      flush st seg acc lead pendLead =
        let units = reverse seg
            withExtra = [ (u, uW u + IM.findWithDefault 0 k extraMap) | (k, u) <- units ]
            segW = sum (map snd withExtra)
            st' = st { xsSeg = segW }
            x0 = segStart st'
            (acc', e) = foldl' (\(a, x) (u, w) -> (PU u x w : a, x + w)) (acc, x0) withExtra
            lead' = case pendLead of
              Just (from, ldr, rp) | ldr /= LeaderNone && x0 > from -> (from, x0, ldr, rp) : lead
              _ -> lead
        in (acc', lead', e)
      (pus0, leaders) = placed
      lblPus = snd (foldl' (\(x, a) u -> (x + uW u, a ++ [PU u x (uW u)])) (lblX, []) lblUs)
      pus = lblPus ++ pus0
      base = top + baseOff
      bottom = top + h
      dx = colX + shift
      bgPar = case ppShade (parProps p) of
        Just c -> Just c
        Nothing -> scBg sc
      runs = mkRuns cx sc bgPar dx base top bottom pus
      hyphRun = case hyph of
        Just hu | (PU _ lx lw : _) <- reverse pus ->
          [ ItGlyphs r | r <- hyphenRun cx sc bgPar (hyphenRp hu) (dx + lx + lw) base top bottom ]
        _ -> []
      objs = concat [ objItem u (dx + x) base | PU u x _ <- pus ]
      fields = [ ItField PlacedField { pfKind = fld, pfFmt = fmt, pfSect = scSect sc, pfProps = rp
                                     , pfColor = autoColor (rpColor rp) bgPar, pfX = dx + x
                                     , pfBase = base - rpPosition rp, pfW = w, pfTop = top, pfBottom = bottom
                                     , pfDecor = noDecor black }
               | PU u x w <- pus, KField rp fld fmt <- [uKind u] ]
      leads = concat [ leaderItems cx sc bgPar rp ldr (dx + a) (dx + b) base top bottom | (a, b, ldr, rp) <- leaders ]
  in leads ++ runs ++ hyphRun ++ objs ++ fields
  where
    isTabU u = case uKind u of
      KTab _ -> True
      KPTab _ _ -> True
      _ -> False
    objItem u x base = case uKind u of
      KObj io asc desc avail ->
        let rise = rpPosition (ioProps io)
        in [ ItObject PlacedObj { poBox = Box x (base - rise - asc) (uW u) (asc + desc)
                                , poObject = ioObject io, poAvail = avail, poProps = ioProps io } ]
      _ -> []

-- Group placed units into runs: consecutive pieces of the same glyph run.
mkRuns :: Cx -> SCx -> Maybe Color -> Twip64 -> Twip64 -> Twip64 -> Twip64 -> [PU] -> [Item]
mkRuns _ _ bg dx base top bottom pus = concatMap emit (groups flat)
  where
    flat = [ (rr, dx + x, w, gs) | PU u x w <- pus, Piece rr gs <- uPieces u ]
    groups [] = []
    groups (a@(rr, _, _, _) : rest) =
      let (same, others) = span (\(r, _, _, _) -> rrKey r == rrKey rr) rest
      in (a : same) : groups others
    emit [] = []
    emit g@((rr, x0, _, _) : _) =
      let rp = rrRp rr
          glyphs = concat [ [ pg { lgX = lgX pg + (x - x0) } | pg <- gs ] | (_, x, _, gs) <- g ]
          (_, xl, wl, _) = last g
          w = xl + wl - x0
          bgHere = case rpHighlight rp of
            Just c -> Just c
            Nothing -> case rpShade rp of
              Just c -> Just c
              Nothing -> bg
          col = autoColor (rpColor rp) bgHere
          lm = rrMet rr
          b = base - rrRise rr
          ulCol = fromMaybe col (rpUlColor rp)
          dec = Decor { dcUnder = rpUnderline rp, dcUlColor = ulCol
                      , dcUlY = b + lmUlPos lm, dcUlThick = lmUlThick lm
                      , dcStrike = rpStrike rp, dcStY = b - lmStPos lm, dcStThick = lmStThick lm }
          run = PlacedRun { prFace = rrFace rr, prEm = rrEm rr, prHScale = rrHS rr, prColor = col
                          , prX = x0, prBase = b, prW = w, prTop = top, prBottom = bottom
                          , prGlyphs = glyphs, prDecor = dec }
          bgRects = [ ItRect (Box x0 (b - lmAscent lm) w (lmAscent lm + lmDescent lm)) c
                    | c <- mapMaybe id [rpShade rp, rpHighlight rp] ]
      in bgRects ++ [ItGlyphs run]

-- A hyphen drawn at a soft-hyphen break.
hyphenRun :: Cx -> SCx -> Maybe Color -> RunProps -> Twip64 -> Twip64 -> Twip64 -> Twip64 -> [PlacedRun]
hyphenRun cx _ bg rp x base top bottom =
  [ PlacedRun { prFace = grFace gr, prEm = grEm gr, prHScale = grHScale gr, prColor = autoColor (rpColor rp) bg
              , prX = x, prBase = base - grRise gr, prW = grWidth gr, prTop = top, prBottom = bottom
              , prGlyphs = snd (foldl' (\(gx, a) g -> (gx + sgAdv g, a ++ [PlacedGlyph (sgGid g) gx (sgAdv g) T.empty])) (0, []) (grGlyphs gr))
              , prDecor = noDecor black }
  | gr <- take 1 (shapeRun (cxFT cx) rp "-") ]

-- A tab leader: its character repeated across the gap.
leaderItems :: Cx -> SCx -> Maybe Color -> RunProps -> TabLeader -> Twip64 -> Twip64 -> Twip64 -> Twip64 -> Twip64 -> [Item]
leaderItems cx _ bg rp ldr a b base top bottom =
  let ch = case ldr of
        LeaderDot -> "."
        LeaderHyphen -> "-"
        LeaderUnderscore -> "_"
        LeaderMiddleDot -> "\x00b7"
        LeaderNone -> ""
  in case shapeRun (cxFT cx) rp ch of
       (gr : _) | (g : _) <- grGlyphs gr, sgAdv g > 0, b > a ->
         -- As many whole leader characters as fit, spread evenly over the
         -- whole gap so the leader runs from the text to the text.
         let w = sgAdv g
             n = fromIntegral (min 2000 ((b - a) `div` w)) :: Int
             step = if n > 0 then (b - a) `div` fromIntegral n else w
         in [ ItGlyphs PlacedRun
                { prFace = grFace gr, prEm = grEm gr, prHScale = grHScale gr, prColor = autoColor (rpColor rp) bg
                , prX = a, prBase = base - grRise gr, prW = b - a, prTop = top, prBottom = bottom
                , prGlyphs = [ PlacedGlyph (sgGid g) (fromIntegral k * step) step T.empty | k <- [0 .. n - 1] ]
                , prDecor = noDecor black } | n > 0 ]
       _ -> []

------------------------------------------------------------------------------
-- The block flow

-- The column being filled, in page space.
data Geo = Geo
  { gX, gW    :: !Twip64
  , gTop      :: !Twip64
  , gBottom   :: !Twip64        -- ^ Before footnotes.
  , gCol      :: !Int           -- ^ Column index (which footnote area).
  , gForce    :: !Bool          -- ^ An empty column always takes its first line (or row slice).
  , gRefs     :: !FloatRefs
  , gNotes    :: !Bool          -- ^ Footnotes go to the bottom of this column.
  }

-- One column's footnote area: height and items (x from the column's left,
-- y from the area's top).
data Area = Area
  { arH     :: !Twip64
  , arItems :: [Item]
  , arAfter :: !Twip64        -- ^ The last note's space after: kept only if another follows.
  }

data Notes = Notes
  { nsAreas   :: !(IM.IntMap Area)
  , nsFrozenH :: !Twip64        -- ^ Height of areas of bands already closed (at the page bottom).
  , nsFrozen  :: [Item]         -- ^ Their items, in page space.
  , nsCont    :: !(Maybe NoteCont)
  , nsQueue   :: !(Seq QueuedNote)
  , nsDone    :: !Int
  , nsStarted :: !Int
  , nsSplit   :: !Bool          -- ^ A note on this page continues on the next: later ones queue.
  , nsDropped :: !Bool          -- ^ The pending queue was full: some notes are not shown.
  }

-- | Footnotes that may wait for a page at once. A document referencing more
-- notes than its pages can hold queues them all; past this many the rest
-- are not set (with a note), so a checkpoint stays small.
maxPendingNotes :: Int
maxPendingNotes = 1024

emptyNotes :: Notes
emptyNotes = Notes IM.empty 0 [] Nothing Seq.empty 0 0 False False

data Flow = Flow
  { flY        :: !Twip64
  , flItems    :: [Item]          -- ^ Reversed.
  , flBehind   :: [Item]          -- ^ Reversed.
  , flFront    :: [Item]          -- ^ Reversed.
  , flColEmpty :: !Bool
  , flPageBody :: !Bool
  , flLines    :: !Int
  , flPrev     :: !(Maybe Par)
  , flAfter    :: !Twip64
  , flNatTop   :: !Bool           -- ^ The column top was reached by natural flow: its first space-before is dropped.
  , flCounter  :: !Int
  , flNotes    :: !Notes
  , flExcl     :: [Excl]
  , flFloatN   :: !Int
  , flKeepUntil :: !Int
  , flRefsOut  :: [(Int, Int)]    -- ^ Footnote references met in a story that has no area of its own (a cell).
  , flPNotes   :: [String]
  , flPre      :: !(M.Map (Int, Int) Box)
  , flLog      :: [((Int, Int), Box)]
  , flReflow   :: !Bool
  , flBandMax  :: !Twip64         -- ^ The lowest column bottom of the band so far.
  , flLastExtra :: !Twip64        -- ^ The last line's room below its text (see 'soHText').
  , flPreHit   :: [(Int, Int)]    -- ^ Pre-registered floats whose anchor this pass reached.
  , flDefer    :: [(Int, Int)]    -- ^ Floats whose anchor the re-flow moved off the page: the page ends before it.
  }

emptyFlow :: Twip64 -> Flow
emptyFlow y = Flow
  { flY = y, flItems = [], flBehind = [], flFront = [], flColEmpty = True, flPageBody = False
  , flLines = 0, flPrev = Nothing, flAfter = 0, flNatTop = False, flCounter = 1, flNotes = emptyNotes
  , flExcl = [], flFloatN = 0, flKeepUntil = -1, flRefsOut = [], flPNotes = [], flPre = M.empty
  , flLog = [], flReflow = False, flBandMax = 0, flLastExtra = 0, flPreHit = [], flDefer = [] }

data Stop = SFull | SColBreak | SPageBreak | SEnd
  deriving (Eq, Show)

-- The usable bottom of the column, footnotes taken off.
effBottom :: Geo -> Flow -> Twip64
effBottom geo fl
  | gNotes geo = gBottom geo - nsFrozenH (flNotes fl) - maybe 0 arH (IM.lookup (gCol geo) (nsAreas (flNotes fl)))
  | otherwise = gBottom geo

note :: String -> Flow -> Flow
note s fl = if s `elem` flPNotes fl then fl else fl { flPNotes = s : flPNotes fl }

-- Flow a story's blocks into a column from a position until the column is
-- full, an explicit break, or block @limit@.
flowBlocks :: Cx -> SCx -> Seq Block -> Int -> Geo -> Flow -> (Int, BlockCursor) -> (Flow, Stop, (Int, BlockCursor))
flowBlocks cx sc story limit geo = go
  where
    n = Seq.length story
    go fl (b, cur)
      | b >= limit || b >= n = (fl, SEnd, (b, BCStart))
      | flLines fl >= lcMaxLines (cxCaps cx) = (note "line cap reached on a page" fl, SFull, (b, cur))
      | otherwise = case Seq.index story b of
          BPar p
            | scBody sc && b == limit - 1 && limit < n && Seq.null (parInlines p) && Seq.null (parFloats p)
              && not (isJust (parList p)) ->
                -- An empty paragraph that only carries a section break takes
                -- no room (LibreOffice drops it on import).
                go fl (b + 1, BCStart)
            | needKeep b p cur fl ->
                let c = chainEnd b
                    fits f = let (_, st, (b', cur')) = flowBlocks cx sc story (c + 1) geo f { flKeepUntil = c } (b, BCStart)
                             in st == SEnd || st == SPageBreak || st == SColBreak || b' > c || (b' == c && notStart cur')
                    fresh = fl { flY = gTop geo, flColEmpty = True, flItems = [], flPrev = Nothing, flAfter = 0 }
                in if fits fl || not (fits fresh) then par p fl { flKeepUntil = c } else (fl, SFull, (b, BCStart))
            | otherwise -> par p fl
          BTable t -> table t fl
      where
        par p fl' = case placePar cx sc story b p cur geo fl' of
          (fl2, Nothing) -> go fl2 (b + 1, BCStart)
          (fl2, Just (s, pos)) -> (fl2, s, pos)
        table t fl' =
          let gap = if flColEmpty fl' then 0 else flAfter fl'
              y0 = flY fl' + gap
              force = gForce geo && flColEmpty fl'
              memo = if scBody sc && scDepth sc == 0 then IML.lookup b (cxTbl cx) else Nothing
              out = layoutTable (tableEnv cx sc geo force memo) t (gX geo) (gW geo) y0 (effBottom geo fl') cur (flCounter fl')
          in if not (toPlacedAny out) && not force
               then (fl', SFull, (b, cur))
               else
                 let fl2 = addRefs cx sc geo (toRefs out)
                             fl' { flY = toBottom out, flItems = reverse (toItems out) ++ flItems fl'
                                 , flColEmpty = False, flPageBody = flPageBody fl' || scBody sc
                                 , flPrev = Nothing, flAfter = 0, flCounter = toCounter out, flLastExtra = 0
                                 , flLines = flLines fl' + toRows out
                                 , flPNotes = foldr (\s acc -> if s `elem` acc then acc else s : acc) (flPNotes fl') (toNotes out) }
                 in case toResume out of
                      Nothing -> go fl2 (b + 1, BCStart)
                      Just rc -> (fl2, SFull, (b, rc))
    notStart c = case c of
      BCStart -> False
      _ -> True
    needKeep b p cur fl = scBody sc && ppKeepNext (parProps p) && notStartC cur && not (flColEmpty fl)
                          && b > flKeepUntil fl
      where notStartC c = case c of
              BCStart -> True
              _ -> False
    chainEnd b = let lim = min (n - 1) (min (limit - 1) (b + 64))
                     isKeep k = case Seq.index story k of
                       BPar q -> ppKeepNext (parProps q)
                       _ -> False
                     walk k | k >= lim = lim
                            | isKeep k = walk (k + 1)
                            | otherwise = k
                 in walk b

-- Footnote references met inside a table: their notes are added to the
-- column's area after the rows that hold them (no fitting).
addRefs :: Cx -> SCx -> Geo -> [(Int, Int)] -> Flow -> Flow
addRefs cx sc geo refs fl
  | null refs = fl
  | not (gNotes geo) = fl { flRefsOut = reverse refs ++ flRefsOut fl }
  | otherwise = case addNotes cx sc geo fl (flY fl) refs True of
      Just ns -> fl { flNotes = ns }
      Nothing -> fl

-- What the table layout needs: cells are stories laid out by this module.
tableEnv :: Cx -> SCx -> Geo -> Bool -> Maybe [(Twip64, Twip64)] -> TEnv
tableEnv cx sc geo force memo = TEnv
  { teCell = \req ->
      let sc' = sc { scBody = False, scInTable = True, scDepth = scDepth sc + 1, scBg = crBg req, scCellMarB = crMarB req
                   , scGrid = if setAdjustLineHeightInTable (dmSettings (cxDM cx)) then scGrid sc else 0 }
          so = layStory cx sc' (crBlocks req) (crStart req) (crW req) (crAvail req) (crForce req) (crCounter req) Nothing
      in CellOut { coItems = soBehind so ++ soItems so ++ soFront so, coH = soH so, coResume = soResume so
                 , coCounter = soCounter so, coRefs = soRefs so }
  , teMinMax = \w bs -> storyMinMax cx sc w bs
  , teForce = force
  , teDepth = scDepth sc
  , tePageH = gBottom geo - gTop geo
  , teMemo = memo }

-- A story laid out on its own: items relative to its top-left.
data StoryOut = StoryOut
  { soItems   :: [Item]
  , soBehind  :: [Item]
  , soFront   :: [Item]
  , soH       :: !Twip64
  , soHText   :: !Twip64        -- ^ To the bottom of the last line's text: no space after, no line-rule extra (a note in its area).
  , soResume  :: !(Maybe (Int, BlockCursor))
  , soCounter :: !Int
  , soRefs    :: [(Int, Int)]
  , soNotes   :: [String]
  }

layStory :: Cx -> SCx -> Seq Block -> (Int, BlockCursor) -> Twip64 -> Twip64 -> Bool -> Int -> Maybe (Twip64, Twip64, FloatRefs) -> StoryOut
layStory cx sc blocks start w avail force ctr pageRefs =
  let avail' = min avail (22 * twip64PerInch)
      refs = case pageRefs of
        Just (ox, oy, rf) ->
          let sh b' = b' { bxX = bxX b' - ox, bxY = bxY b' - oy }
          in rf { rfPage = sh (rfPage rf), rfMargin = sh (rfMargin rf), rfColumn = Box 0 0 w avail' }
        Nothing -> FloatRefs { rfPage = Box 0 0 w avail', rfMargin = Box 0 0 w avail', rfColumn = Box 0 0 w avail'
                             , rfParaY = 0, rfLineY = 0, rfCharX = 0, rfEvenPage = False }
      geo = Geo { gX = 0, gW = max 1 w, gTop = 0, gBottom = avail, gCol = 0, gForce = force, gRefs = refs, gNotes = False }
      fl0 = (emptyFlow 0) { flCounter = ctr }
      (fl, stop, pos) = flowBlocks cx sc { scBody = False } blocks maxBound geo fl0 start
      resume = case stop of
        SEnd -> Nothing
        _ -> Just pos
      h = flY fl + (if stop == SEnd then flAfter fl else 0)
  in StoryOut { soItems = reverse (flItems fl), soBehind = reverse (flBehind fl), soFront = reverse (flFront fl)
              , soH = h, soHText = flY fl - flLastExtra fl, soResume = resume, soCounter = flCounter fl, soRefs = reverse (flRefsOut fl)
              , soNotes = flPNotes fl }

-- A min/max measurement in progress (strict, so nothing it read is kept).
data MinMax = MinMax !Int !Twip64 !Twip64 !Twip64

-- The minimum and maximum content widths of a story (for auto-fit tables):
-- the widest unbreakable stretch, and the widest paragraph set on one line,
-- each with its indents.
storyMinMax :: Cx -> SCx -> Twip64 -> Seq Block -> (Twip64, Twip64)
storyMinMax cx sc w bs = go 0 0 (toList (Seq.take 200 bs))
  where
    -- Strict throughout: the widths outlive the measurement (they are kept
    -- in 'leTables' for the document's lifetime), and a lazy component would
    -- keep every measured paragraph's shaped units alive with it.
    go !a !b [] = (a, b)
    go !a !b (blk : rest) = case one blk of
      (c, d) -> go (max a c) (max b d) rest
    one blk = case blk of
      BPar p ->
        let us = take 20000 (parUnits cx sc w p 0 0 1)
            (il, ir, iF) = indents p
            ind = max 0 il + max 0 ir
            win = mkWin (cxRules cx) 0 us
            tabW = setDefaultTab (dmSettings (cxDM cx))
            -- widest stretch between break opportunities, and the total
            step (MinMax k bst c tot) u =
              let brk = k > 0 && classAt win k /= NoBreak
                  c' = (if brk then 0 else c) + (if isHang u then 0 else uW u)
              in MinMax (k + 1) (max bst c') c' (tot + (if isTabUnit u then tabW else uW u))
            MinMax _ best cur total = foldl' step (MinMax 0 0 0 0) us
            lblW = maybe 0 (\l -> measureRun (cxFT cx) (llProps l) (llText l)) (parList p)
            !lo = max best cur + ind + max 0 iF
            !hi = total + ind + max 0 iF + lblW
        in (lo, hi)
      BTable t ->
        let cols = measureTable (\cw b -> storyMinMax cx sc cw b) t
            !lo = sum (map fst cols)
            !hi = sum (map snd cols)
        in (lo, hi)
    isTabUnit u = case uKind u of
      KTab _ -> True
      KPTab _ _ -> True
      _ -> False

-- Place footnotes for a line whose bottom is at @lineBottom@. 'Nothing'
-- when the line cannot stay here (no room even for the start of its first
-- note) and is not forced.
addNotes :: Cx -> SCx -> Geo -> Flow -> Twip64 -> [(Int, Int)] -> Bool -> Maybe Notes
addNotes cx sc geo fl lineBottom refs forced = go (flNotes fl) True refs
  where
    dm = cxDM cx
    colW = gW geo
    cap = lcMaxFootnotes (cxCaps cx)
    go ns _ [] = Just ns
    go ns firstRef ((nid, num) : rest)
      | nsSplit ns || nsStarted ns >= cap = go (queue ns nid num) False rest
      | otherwise =
          let area = IM.findWithDefault (Area 0 [] 0) (gCol geo) (nsAreas ns)
              sep = if arH area == 0 then sepHeight cx else arAfter area
              base = gBottom geo - nsFrozenH ns
              room = base - lineBottom - arH area - sep
              blocks = IM.findWithDefault Seq.empty nid (dmFootnotes dm)
              scN = (storyCx dm (scSect sc) (scPage sc)) { scMark = if num > 0 then formatNumber (scFootFmt sc) num else T.empty }
              so = layStory cx scN blocks (0, BCStart) colW (max 0 room) False 1 Nothing
              placedSome = not (null (soItems so)) || soH so > 0 || Seq.null blocks
          in if room < 0 || not placedSome
               then if firstRef && not forced then Nothing else go (queue ns nid num) False rest
               else
                 let items = translateItems 0 (arH area + sep) (soItems so)
                     sepItems = if arH area == 0 then [sepRule cx False colW] else []
                     area' = Area (arH area + sep + noteH so) (arItems area ++ sepItems ++ items) (soH so - noteH so)
                     ns1 = ns { nsAreas = IM.insert (gCol geo) area' (nsAreas ns), nsStarted = nsStarted ns + 1 }
                     ns2 = case soResume so of
                       Nothing -> ns1 { nsDone = nsDone ns1 + 1 }
                       Just (blk, rc) -> ns1 { nsCont = Just (NoteCont nid num (scSect sc) blk rc), nsSplit = True }
                 in go ns2 False rest
    -- The queue of notes waiting for a page is capped ('maxPendingNotes');
    -- past it a note is not set at all, and the page says so.
    queue ns nid num
      | Seq.length (nsQueue ns) >= maxPendingNotes = ns { nsDropped = True }
      | otherwise = let !q = QueuedNote nid num (scSect sc) in ns { nsQueue = nsQueue ns Seq.|> q }

-- A note's height in its area: to the bottom of its last line.
noteH :: StoryOut -> Twip64
noteH = soHText

-- The footnote separator: a short rule (or a full-width one before a note
-- continued from an earlier page), centred in a line of the default style.
sepRule :: Cx -> Bool -> Twip64 -> Item
sepRule cx cont colW =
  let w = if cont then colW else min colW (144 * twip64PerPt)
      y = sepHeight cx `div` 2
  in ItRule (Rule 0 y w y (Border BsSingle (twip64PerPt `div` 2) 0 black))

sepHeight :: Cx -> Twip64
sepHeight cx = let lm = runMetrics (cxFT cx) (dmDefaultRun (cxDM cx)) in lmAscent lm + lmDescent lm + lmLineGap lm

------------------------------------------------------------------------------
-- A paragraph in a column

-- Place a paragraph (or the rest of one) in a column. 'Nothing': it is
-- complete; otherwise why it stopped and where it picks up.
placePar :: Cx -> SCx -> Seq Block -> Int -> Par -> BlockCursor -> Geo -> Flow -> (Flow, Maybe (Stop, (Int, BlockCursor)))
placePar cx sc story b p cur geo fl0
  | scBody sc && isStart && ppPageBreakBefore pp && flPageBody fl0 = (fl0, Just (SPageBreak, (b, BCStart)))
  -- A paragraph whose float the re-flow pushed off this page goes to the next
  -- page with it (unless nothing precedes it here).
  | scBody sc && not (flColEmpty fl0) && any (\fi -> (b, fi) `elem` flDefer fl0) (IS.toList (IS.fromList [0 .. Seq.length (parFloats p) - 1] `IS.difference` placed0))
      = (fl0, Just (SFull, (b, cur)))
  | otherwise = lineLoop flStart ps0 0 [] y0
  where
    dm = cxDM cx
    pp = parProps p
    nInl = Seq.length (parInlines p)
    (i0, off0, placed0, isStart) = case cur of
      BCPar i o s | i >= 0 && i <= nInl -> (i, o, s, False)
      _ -> (0, 0, IS.empty, True)
    firstLine = i0 == 0 && off0 == 0
    colW = gW geo
    emptyBefore = flColEmpty fl0
    -- Spacing before.
    startsWithBreak = case Seq.lookup i0 (parInlines p) of
      Just (IBreak _ k) | scBody sc, isPageish k -> True
      _ -> False
    inTableNoCtx = scInTable sc && not (setAllowSpaceOfSameStyleInTable (dmSettings dm))
    sameStyle = case flPrev fl0 of
      Just q -> ppStyle (parProps q) == ppStyle pp && not inTableNoCtx
      Nothing -> False
    afterPrev | flColEmpty fl0 = 0
              | sameStyle, Just q <- flPrev fl0, ppContextual (parProps q) = 0
              | otherwise = flAfter fl0
    before | not isStart || startsWithBreak = 0
           | sameStyle && ppContextual pp = 0
           | flColEmpty fl0 && flNatTop fl0 && scBody sc = 0
           -- At the top of a page after an explicit or section break the
           -- previous paragraph's space after still takes its share
           -- (LibreOffice's reading of Word's spacing).
           | flColEmpty fl0 && scBody sc && b > 0, Just (BPar q) <- Seq.lookup (b - 1) story =
               max 0 (ppSpaceBefore pp - ppSpaceAfter (parProps q))
           | otherwise = ppSpaceBefore pp
    -- Borders.
    bd = ppBorders pp
    joinedPrev = isStart && maybe False (sameGroup p) (flPrev fl0) && not (flColEmpty fl0)
    joinedNext = case Seq.lookup (b + 1) story of
      Just (BPar q) -> sameGroup p q
      _ -> False
    topB | joinedPrev = pbdBetween bd
         | otherwise = pbdTop bd
    topExtra = if borderVisible topB then bdSpace topB + borderSpan topB else 0
    -- Space after the previous paragraph and before this one collapse to
    -- the larger, or add up under doNotUseHTMLParagraphAutoSpacing.
    y0 = flY fl0 + (if setNoHtmlParaSpacing (dmSettings dm) then afterPrev + before else max afterPrev before)
    boxTop = y0
    -- Floats.
    flF = placeFloats cx sc b p placed0 geo boxTop fl0
    flStart = fst flF
    placedF = snd flF
    ps0 = mkPSt cx sc colW p i0 off0 firstLine (flCounter fl0)
    markH = let m = lineMetricsOf cx p True [] Nothing; (h, _) = lineBox sc p m m in h
    cursorOf ps = let (i, o) = (pInl ps, pChr ps)
                  in if i == 0 && o == 0 && IS.null placedF then BCStart else BCPar i o placedF

    -- The lines.
    lineLoop :: Flow -> PSt -> Int -> [(Flow, PSt)] -> Twip64 -> (Flow, Maybe (Stop, (Int, BlockCursor)))
    lineLoop fl ps k snaps y
      | flLines fl >= lcMaxLines (cxCaps cx) = stopAt (note "line cap reached on a page" fl) ps k SFull
      | breakFirst ps =
          -- Rule 3: a page or column break at a line start with more after it.
          let kind = case pUnits ps of
                (u : _) | KBreak _ bk <- uKind u -> bk
                _ -> BrPage
              ps' = ps { pUnits = drop 1 (pUnits ps), pOff = pOff ps + 1, pFirst = False
                       , pInl = fst (posOf p (drop 1 (pUnits ps))), pChr = snd (posOf p (drop 1 (pUnits ps))) }
              s = if isColBreak kind then SColBreak else SPageBreak
          in finishPortion fl k y (Just (s, (b, cursorOf ps')))
      | otherwise =
          let yTop = if k == 0 then y + topExtra else y
              est = case snaps of
                [] -> markH
                _ -> max markH (flY fl - fst (prevTop snaps))
              (yL, ival) = findInterval fl yTop est
          in case setLine ival yL ps of
               Nothing -> finishPortion fl k y Nothing
               Just ln0 ->
                 let (yL', ln) = if lnH ln0 > est
                                   then let (yy, iv) = findInterval fl yTop (lnH ln0)
                                        in if iv /= ival || yy /= yL
                                             then maybe (yL, ln0) (\l -> (yy, l)) (setLine iv yy ps)
                                             else (yL, ln0)
                                   else (yL, ln0)
                     bottom = yL' + lnH ln
                     forced = gForce geo && flColEmpty fl && k == 0
                     -- In a table cell the paragraph's space after is part
                     -- of the row, so its last line must leave room for it,
                     -- less what the cell's bottom margin already gives
                     -- (both measured on LibreOffice's page breaks).
                     cellAfter = if scInTable sc && lnLast ln then max 0 (ppSpaceAfter pp - scCellMarB sc) else 0
                     fitsBody = bottom + cellAfter <= effBottom geo fl
                     notesR | null (lnRefs ln) = Just (flNotes fl)
                            | gNotes geo = addNotes cx sc geo fl bottom (lnRefs ln) forced
                            | otherwise = Just (flNotes fl)
                 in case notesR of
                      Just ns | fitsBody || forced ->
                        let fl' = fl { flY = bottom, flItems = reverse (lnItems ln) ++ flItems fl
                                     , flColEmpty = False, flPageBody = flPageBody fl || scBody sc
                                     , flLines = flLines fl + 1, flCounter = pCounter (lnNext ln), flNotes = ns
                                     , flLastExtra = lnExtra ln
                                     , flPNotes = if lnTrunc ln && "a text box line too long to show whole was cut" `notElem` flPNotes fl
                                                    then "a text box line too long to show whole was cut" : flPNotes fl else flPNotes fl
                                     , flRefsOut = if gNotes geo then flRefsOut fl else reverse (lnRefs ln) ++ flRefsOut fl }
                            snaps' = (fl, ps) : snaps
                            k' = k + 1
                        in case lnEnd ln of
                             LBreak bk | scBody sc, isPageish bk ->
                               let s = if isColBreak bk then SColBreak else SPageBreak
                               in if lnLast ln
                                    then finishPortionDone fl' k' bottom s
                                    else finishPortion fl' k' bottom (Just (s, (b, cursorOf (lnNext ln))))
                             LBreak (BrLine clr) | clr /= ClearNone ->
                               let y2 = clearBelow clr (flExcl fl') (gX geo + colW `div` 2) bottom 0
                               in continueOrEnd fl' { flY = y2 } (lnNext ln) k' snaps' y2 ln
                             _ -> continueOrEnd fl' (lnNext ln) k' snaps' bottom ln
                      _ -> splitHere fl ps k snaps

    continueOrEnd fl ps k snaps y ln
      | lnLast ln = finishPortion fl k y Nothing
      | otherwise = lineLoop fl ps k snaps y

    prevTop snaps = case snaps of
      ((f, _) : _) -> (flY f, ())
      [] -> (flY fl0, ())

    breakFirst ps = scBody sc && case pUnits ps of
      (u : rest) | KBreak _ bk <- uKind u, isPageish bk -> not (null rest)
      _ -> False

    findInterval fl y h =
      let colL = gX geo; colR = gX geo + colW
      in case lineIntervals (flExcl fl) y h (colL, colR) of
           Right ivs -> (y, [ (l - colL, r - colL) | (l, r) <- ivs ])
           Left y' | y' > y && y' < effBottom geo fl -> findInterval fl y' h
                   | otherwise -> (y, [(0, colW)])

    -- A line set in one or more stretches beside floats: each stretch takes
    -- the text the one before it left, all on one band.
    setLine ivs yy ps = case ivs of
      [] -> nextLine cx sc p (gX geo) colW (0, colW) yy ps
      (iv : more) -> do
        l1 <- nextLine cx sc p (gX geo) colW iv yy ps
        pure (extend l1 more)
      where
        extend l [] = l
        extend l (iv : more)
          | lnLast l = l
          | otherwise = case lnEnd l of
              LBreak bk | isPageish bk -> l
              _ -> case nextLine cx sc p (gX geo) colW iv yy (lnNext l) of
                Nothing -> l
                Just l2 -> extend l2 { lnH = max (lnH l) (lnH l2), lnItems = lnItems l ++ lnItems l2
                                     , lnRefs = lnRefs l ++ lnRefs l2, lnWidthL = lnWidthL l } more

    -- The line did not fit: keep rules decide where the column ends.
    splitHere fl ps k snaps
      | k == 0 = (fl0, Just (SFull, (b, cur)))
      | keeps && isStart && movable && ppKeepLines pp && fitsColumn =
          (fl0, Just (SFull, (b, BCStart)))
      | keeps && ppWidowControl pp && firstLine && k == 1 && movable =
          (fl0, Just (SFull, (b, BCStart)))
      | keeps && ppWidowControl pp && k >= 2 && remainingOne ps =
          case snaps of
            ((flB, psB) : _)
              | k - 1 == 1 && firstLine && movable -> (fl0, Just (SFull, (b, BCStart)))
              | otherwise -> stopAt flB psB (k - 1) SFull
            [] -> stopAt fl ps k SFull
      | otherwise = stopAt fl ps k SFull
      where
        fitsColumn =
          let colH = gBottom geo - gTop geo
              placedH = flY fl - boxTop
              go acc st n
                | acc > colH = False
                | n > 4000 = False
                | otherwise = case nextLine cx sc p 0 colW (0, colW) 0 st of
                    Nothing -> True
                    Just l -> go (acc + lnH l) (lnNext l) (n + 1 :: Int)
          in go placedH ps 0
    -- Keep rules hold in the body only: a row splits wherever its cells'
    -- lines fall (LibreOffice, measured; not in notes, headers or boxes).
    keeps = scBody sc
    -- Moving the paragraph on is allowed when something precedes it here,
    -- or, in a cell, when the cell need not take a line (its row can move).
    movable = not emptyBefore || (not (scBody sc) && not (gForce geo))
    remainingOne ps = case nextLine cx sc p 0 colW (0, colW) 0 ps of
      Just l -> case nextLine cx sc p 0 colW (0, colW) 0 (lnNext l) of
        Nothing -> True
        Just _ -> False
      Nothing -> False

    stopAt fl ps k s = finishPortion fl k (flY fl) (Just (s, (b, cursorOf ps)))

    -- The paragraph's portion in this column is over: draw its shading and
    -- borders, and record the spacing after it.
    finishPortion :: Flow -> Int -> Twip64 -> Maybe (Stop, (Int, BlockCursor)) -> (Flow, Maybe (Stop, (Int, BlockCursor)))
    finishPortion fl k y stopR =
      let botB = if joinedNext && stopR == Nothing then noBorder else pbdBottom bd
          botExtra = if borderVisible botB && k > 0 then bdSpace botB + borderSpan botB else 0
          yEnd = y + botExtra
          deco = if k > 0 then parDecor cx p (gX geo) colW boxTop yEnd topB botB else ([], [])
          fl' = fl { flY = yEnd
                   , flItems = reverse (snd deco) ++ insertUnder (fst deco) (countNew fl) (flItems fl)
                   , flPrev = Just p
                   , flAfter = case stopR of
                       Nothing -> ppSpaceAfter pp
                       Just _ -> 0 }
      in (fl', stopR)
    finishPortionDone :: Flow -> Int -> Twip64 -> Stop -> (Flow, Maybe (Stop, (Int, BlockCursor)))
    finishPortionDone fl k y s =
      let (fl', _) = finishPortion fl k y Nothing
      in (fl' { flAfter = 0 }, Just (s, (b + 1, BCStart)))
    countNew fl = length (flItems fl) - length (flItems flStart)

-- Put a paragraph's shading under its lines: the newest @n@ items of the
-- reversed list are the paragraph's.
insertUnder :: [Item] -> Int -> [Item] -> [Item]
insertUnder [] _ xs = xs
insertUnder under n xs = let (mine, older) = splitAt n xs in mine ++ reverse under ++ older

isPageish :: BreakKind -> Bool
isPageish k = case k of
  BrPage -> True
  BrColumn -> True
  _ -> False

isColBreak :: BreakKind -> Bool
isColBreak k = case k of
  BrColumn -> True
  _ -> False

-- Paragraphs that share one border box.
sameGroup :: Par -> Par -> Bool
sameGroup a q =
  let ba = ppBorders (parProps a)
      anyB = any borderVisible [pbdTop ba, pbdLeft ba, pbdBottom ba, pbdRight ba, pbdBetween ba]
      shaded = ppShade (parProps a)
  in (anyB || isJust shaded) && ba == ppBorders (parProps q) && indents a == indents q
     && shaded == ppShade (parProps q)

-- A paragraph portion's shading (under) and border rules (over).
parDecor :: Cx -> Par -> Twip64 -> Twip64 -> Twip64 -> Twip64 -> Border -> Border -> ([Item], [Item])
parDecor _ p colX colW top bottom topB botB =
  let pp = parProps p
      bd = ppBorders pp
      (il, ir, _) = indents p
      lB = pbdLeft bd; rB = pbdRight bd
      xL = colX + il - (if borderVisible lB then bdSpace lB + borderSpan lB else 0)
      xR = colX + colW - ir + (if borderVisible rB then bdSpace rB + borderSpan rB else 0)
      shade = [ ItRect (Box xL top (max 0 (xR - xL)) (max 0 (bottom - top))) c | Just c <- [ppShade pp] ]
      half x = borderSpan x `div` 2
      rules = [ ItRule (Rule xL (top + half topB) xR (top + half topB) topB) | borderVisible topB ]
           ++ [ ItRule (Rule xL (bottom - half botB) xR (bottom - half botB) botB) | borderVisible botB ]
           ++ [ ItRule (Rule (xL + half lB) top (xL + half lB) bottom lB) | borderVisible lB ]
           ++ [ ItRule (Rule (xR - half rB) top (xR - half rB) bottom rB) | borderVisible rB ]
  in if bottom <= top then ([], []) else (shade, rules)

-- Place the floats of a paragraph that were not placed on an earlier page.
placeFloats :: Cx -> SCx -> Int -> Par -> IS.IntSet -> Geo -> Twip64 -> Flow -> (Flow, IS.IntSet)
placeFloats cx sc b p placed geo paraY fl0 =
  foldl' one (fl0, placed) (zip [0 ..] (toList (parFloats p)))
  where
    one (fl, set) (fi, fo)
      | IS.member fi set = (fl, set)
      | flFloatN fl >= lcMaxFloats (cxCaps cx) = (note "too many floating objects on a page; some not shown" fl, IS.insert fi set)
      | otherwise =
          let refs = (gRefs geo) { rfParaY = paraY, rfLineY = paraY, rfCharX = gX geo + ppIndLeft (parProps p)
                                 , rfColumn = Box (gX geo) (bxY (rfMargin (gRefs geo))) (gW geo) (bxH (rfMargin (gRefs geo))) }
              key = (b, fi)
              pre = if scBody sc then M.lookup key (flPre fl) else Nothing
              box = fromMaybe (resolveFloat refs fo) pre
              it = ItObject PlacedObj { poBox = box, poObject = foObject fo, poAvail = 0, poProps = dmDefaultRun (cxDM cx) }
              ex = if scBody sc then exclusionOf fo box else Nothing
              wraps = isJust ex
              fl1 | foBehind fo = fl { flBehind = it : flBehind fl }
                  | not wraps = fl { flFront = it : flFront fl }
                  | otherwise = fl { flItems = it : flItems fl }
              fl2 = case (ex, pre) of
                (Just e, Nothing) -> fl1 { flExcl = e : flExcl fl1, flLog = (key, box) : flLog fl1
                                         , flReflow = flReflow fl1 || bxY box < paraY }
                (_, Just _) -> fl1 { flPreHit = key : flPreHit fl1 }
                _ -> fl1
              fl3 = case foWrap fo of
                WrapTight _ -> note "tight text wrap shown as a box" fl2
                WrapThrough _ -> note "tight text wrap shown as a box" fl2
                _ -> fl2
          in (fl3 { flFloatN = flFloatN fl3 + 1 }, IS.insert fi set)

------------------------------------------------------------------------------
-- The environment

-- | Build a document's layout environment from its loaded faces: the
-- kinsoku rules from its settings, the default caps, and the two lazy
-- memos: header and footer heights (one entry per section and kind, each
-- pointing at one shared measurement per (story, body width), so a
-- thousand sections naming one header measure it once) and auto-fit table
-- column measures (one entry per top-level auto-fit table). An entry not
-- yet forced holds the 'DocModel': the driver drops the environment with
-- the model.
mkLayoutEnv :: FaceTable -> DocModel -> LayoutEnv
mkLayoutEnv faces dm = env
  where
    env = LayoutEnv
      { leFaces = shareOutlines faces
      , leBreaks = breakRulesFor (dmSettings dm)
      , leHdrFtr = hf
      , leTables = tbls
      , leCaps = defaultLayoutCaps }
    base = LayoutEnv faces (breakRulesFor (dmSettings dm)) M.empty IML.empty defaultLayoutCaps
    cx0 = mkCx base dm
    sc0 = (storyCx dm 0 999) { scBody = True, scRefs = True }
    tbls = IML.fromList [ (i, measureTable (\w bs -> storyMinMax cx0 sc0 w bs) t)
                        | (i, BTable t) <- zip [0 ..] (toList (dmBlocks dm)), tblLayout t == TblAutoFit ]
    secs = zip [0 :: Int ..] (map secProps (toList (dmSections dm)))
    pairs = [ ((sid, sectBodyWidth sp)) | (_, sp) <- secs, k <- [HFDefault, HFFirst, HFEven]
                                        , Just sid <- [hfHeader (spHdrFtr sp) k, hfFooter (spHdrFtr sp) k] ]
    memo :: M.Map (Int, Twip64) Twip64
    memo = M.fromList [ (key, measureHF cx0 dm key) | key <- pairs ]
    hf = M.fromList [ ((si, k), HFHeights (look (hfHeader (spHdrFtr sp) k) sp) (look (hfFooter (spHdrFtr sp) k) sp))
                    | (si, sp) <- secs, k <- [HFDefault, HFFirst, HFEven] ]
    look msid sp = case msid of
      Nothing -> 0
      Just sid -> M.findWithDefault 0 (sid, sectBodyWidth sp) memo

-- | Give every font program of a face table one shared outline per glyph:
-- a glyph's 'glyphPath' is decoded the first time any page asks for it and
-- the same 'Path' is reused by every later occurrence, page and paint (the
-- PDF renderer's per-font table, here per program and lazy). Faces sharing
-- a program (a synthesised bold beside the plain face) share its table.
-- Outlines are unchanged, so pixels are too; the scene's glyph cache keys
-- were already stable ('Cmedit.DocPaint.faceGlyphKey').
shareOutlines :: FaceTable -> FaceTable
shareOutlines ft = ft { ftFaces = IM.map share (ftFaces ft) }
  where
    programs = IM.fromList [ (dfProgram f, memoFont (dfFont f)) | f <- IM.elems (ftFaces ft) ]
    share f = f { dfFont = IML.findWithDefault (dfFont f) (dfProgram f) programsL }
    programsL = IML.fromList (IM.toList programs)

-- A font whose glyph programs are each decoded once: a lazily built binary
-- trie over the glyph id (17 levels, ids below 2^17), so only the glyphs
-- used ever cost anything.
memoFont :: Font -> Font
memoFont fnt = fnt { fnGlyph = \g -> if g < 0 || g >= 131072 then fnGlyph fnt g else lookupT trie 17 g }
  where
    trie = build 17 0
    build :: Int -> Int -> GTrie
    build 0 p = GLeaf (fnGlyph fnt p)
    build d p = GNode (build (d - 1) (2 * p)) (build (d - 1) (2 * p + 1))
    lookupT t d g = case t of
      GLeaf x -> x
      GNode l r -> if testBit g (d - 1) then lookupT r (d - 1) g else lookupT l (d - 1) g

-- Lazy in both children and the leaf: built only where it is walked.
data GTrie = GNode GTrie GTrie | GLeaf Path

-- A header or footer story's height at a width, with "999" for page numbers.
measureHF :: Cx -> DocModel -> (Int, Twip64) -> Twip64
measureHF cx dm (sid, w) = case IM.lookup sid (dmHdrFtrs dm) of
  Nothing -> 0
  Just blocks -> soH (layStory cx (storyCx dm 0 999) blocks (0, BCStart) (max 1 w) maxTwip64 True 1 Nothing)

-- | The checkpoint of page 1: the first section, its starting page number
-- (1 unless 'pnStart' says otherwise), the top of the first block, no
-- footnotes pending, the note counters at the document's starting numbers.
initialPageStart :: DocModel -> PageStart
initialPageStart dm =
  let sp = maybe defaultSectProps secProps (Seq.lookup 0 (dmSections dm))
  in PageStart
       { psPage = 1, psSect = 0
       , psSectPage = maybe 1 id (pnStart (spPgNum sp))
       , psFirstOfSect = True
       , psMode = FlowNormal
       , psBlock = 0, psParOrd = 0, psResume = BCStart
       , psFootnotes = emptyFootnoteState
           { fsNextFoot = npStart (maybe (dmFootnotePr dm) id (spFootnotePr sp)) } }

-- | The checkpoints of a whole document, lazily, first page first: the
-- unfold of 'layoutPage' from 'initialPageStart', keeping only the
-- checkpoints. Never empty.
pageStarts :: LayoutEnv -> DocModel -> [PageStart]
pageStarts env dm = pageStartsFrom env dm (initialPageStart dm)

-- | The checkpoints from a given one on, itself first (resuming a parked
-- document, plan §5.2). Never empty. It stops at the checkpoint whose page
-- index reaches 'lcMaxPages', and at the first successor that fails
-- 'pageStartAdvances'.
pageStartsFrom :: LayoutEnv -> DocModel -> PageStart -> [PageStart]
pageStartsFrom env dm start = go (max 1 (lcMaxPages (leCaps env) - psPage start + 1)) start
  where
    go :: Int -> PageStart -> [PageStart]
    go n ps
      | n <= 1 = [ps]
      | otherwise = ps : case snd (layoutPage env dm ps) of
          Just next | pageStartAdvances ps next -> go (n - 1) next
          _ -> []

------------------------------------------------------------------------------
-- Sections

-- The section containing a block (the last one past the body's end).
sectionOf :: DocModel -> Int -> Int
sectionOf dm b =
  let secs = dmSections dm
      n = Seq.length secs
      go lo hi | lo >= hi = lo
               | otherwise = let mid = (lo + hi + 1) `div` 2
                             in if maybe 0 secStart (Seq.lookup mid secs) <= b then go mid hi else go lo (mid - 1)
  in if n == 0 then 0 else go 0 (n - 1)

secEnd :: DocModel -> Int -> Int
secEnd dm s = case Seq.lookup s (dmSections dm) of
  Just sec | s < Seq.length (dmSections dm) - 1 -> secStart sec + secCount sec
  _ -> Seq.length (dmBlocks dm)

-- The endnote stream that ends before block @nb@ and its section.
endnoteStream :: DocModel -> Int -> (Seq SectEndnote, Int)
endnoteStream dm nb
  | npPos (dmEndnotePr dm) == NpSectEnd =
      let s = if nb >= Seq.length (dmBlocks dm) then Seq.length (dmSections dm) - 1 else sectionOf dm nb - 1
      in (maybe Seq.empty secEndnotes (Seq.lookup s (dmSections dm)), max 0 s)
  | otherwise = (foldl' (Seq.><) Seq.empty (map secEndnotes (toList (dmSections dm))), Seq.length (dmSections dm) - 1)

-- Whether a page (or column) top at a block drops its first space-before:
-- everywhere but the first page and the first page of a section (where the
-- space before less the previous paragraph's space after remains). This is
-- LibreOffice's behaviour, measured (the oracle): after a hard page break
-- and with pageBreakBefore it drops the space too. Word is believed to keep
-- the full space before in all three cases (suppressSpBfAfterPgBrk is the
-- compatibility switch that turns that off); unmeasured, so not followed.
naturalTop :: DocModel -> Int -> BlockCursor -> Bool
naturalTop dm b cur = case cur of
  BCStart | b > 0 ->
    let s = sectionOf dm b
        sectStartHere = s > 0 && maybe False ((== b) . secStart) (Seq.lookup s (dmSections dm))
                        && spBreak (sectAt dm s) /= SbContinuous
    in not sectStartHere
  _ -> False

-- The ordinal of the paragraph a position is in (or the first one after).
-- 'Nothing' for a block that holds no paragraph near the position (a run
-- of vertically merged continuation rows): the caller keeps the previous
-- page's ordinal rather than jumping to the end of the document.
parOrdAt :: DocModel -> Int -> BlockCursor -> Maybe Int
parOrdAt dm b cur = case Seq.lookup b (dmBlocks dm) of
  Nothing -> Just (dmParCount dm)
  Just blk -> blockOrd (maxTableNestDepth + 1) blk cur
  where
    blockOrd :: Int -> Block -> BlockCursor -> Maybe Int
    blockOrd d blk c
      | d <= 0 = Nothing
      | otherwise = case blk of
          BPar p -> Just (parOrd p)
          BTable t ->
            let r = case c of
                  BCTable i _ -> i
                  _ -> 0
            in firstJust [ firstJust [ blockOrd (d - 1) x BCStart | x <- toList (Seq.take 4 (cellBlocks cl)) ]
                         | row <- toList (Seq.take 64 (Seq.drop r (tblRows t))), cl <- toList (rowCells row), cellRowSpan cl > 0 ]
    firstJust xs = case [ x | Just x <- xs ] of
      (x : _) -> Just x
      [] -> Nothing

------------------------------------------------------------------------------
-- Pages

-- Where the body flow stands.
data Pos
  = PBody !Int !BlockCursor
  | PEnd !Int !EndnoteCursor   -- ^ The endnotes ending before block @nb@ (or the document's).
  | PDone

data PEnd = EndNatural | EndExplicit | EndDone
  deriving (Eq)

-- A band: a run of columns across the body, from a y.
data Band = Band
  { bdTop   :: !Twip64
  , bdCols  :: ![(Twip64, Twip64)]   -- ^ Page x and width of each column.
  , bdSep   :: !Bool
  , bdSect  :: !Int
  }

-- What the page knows.
data PCx = PCx
  { pcPS     :: !PageStart
  , pcSP     :: !SectProps
  , pcBody   :: !Box
  , pcRefs   :: !FloatRefs
  , pcNBlk   :: !Int
  }

bandFor :: DocModel -> Box -> Int -> Twip64 -> Band
bandFor dm body s y =
  let sp = sectAt dm s
      cols = spCols sp
      x0 = bxX body
      xs = scanl (\x c -> x + colW c + colGap c) x0 cols
      bw = bxW body
      spans = [ (x, min (colW c) (max 0 (x0 + bw - x))) | (x, c) <- zip xs cols ]
      ok = not (null spans) && all ((> 0) . snd) spans
  in Band { bdTop = y, bdCols = if ok then spans else [(x0, bw)], bdSep = spColSep sp && length cols > 1, bdSect = s }

-- | Lay out the page that starts at a checkpoint, and say where the next
-- one starts ('Nothing' after the document's last page). Pure,
-- deterministic and total; when it returns @Just next@,
-- @'pageStartAdvances' start next@ holds; it never needs media; the page's
-- index, section and number are the checkpoint's.
layoutPage :: LayoutEnv -> DocModel -> PageStart -> (PageLayout, Maybe PageStart)
layoutPage env dm ps
  | not (validStart dm ps) =
      let (w, h) = pageStartSize dm ps
      in ((emptyPageLayout ps (max 1 w) (max 1 h)) { layNotes = ["stale page checkpoint"] }, Nothing)
  | otherwise =
      let (pl, next) = case psMode ps of
            FlowPendingBlank -> blankPage dm ps
            FlowPendingBreak k -> breakPage env dm ps k
            _ -> fullPage env dm ps
          capped = psPage ps >= lcMaxPages (leCaps env)
      in case next of
           Just nx
             | capped -> (addNote "page cap reached" pl, Nothing)
             | not (pageStartAdvances ps nx) -> (addNote "layout stopped: no progress" pl, Nothing)
           _ -> (pl, next)

addNote :: String -> PageLayout -> PageLayout
addNote s pl = if s `elem` layNotes pl then pl else pl { layNotes = layNotes pl ++ [s] }

validStart :: DocModel -> PageStart -> Bool
validStart dm ps =
  let nB = Seq.length (dmBlocks dm)
      b = psBlock ps
      okSect = psSect ps >= 0 && psSect ps < max 1 (Seq.length (dmSections dm))
      okCur = case psResume ps of
        BCStart -> True
        BCPar i o _ -> case Seq.lookup b (dmBlocks dm) of
          Just (BPar p) -> i >= 0 && i <= Seq.length (parInlines p) && o >= 0
                           && (o == 0 || case Seq.lookup i (parInlines p) of
                                           Just (IRun _ t) -> o < T.length t
                                           _ -> False)
          _ -> False
        BCTable r _ -> case Seq.lookup b (dmBlocks dm) of
          Just (BTable t) -> r >= 0 && r < Seq.length (tblRows t)
          _ -> False
      okMode = case psMode ps of
        FlowEndnotes c -> ecNote c >= 0 && ecNote c < Seq.length (fst (endnoteStream dm b)) && ecBlock c >= 0
        FlowPendingBreak k -> k >= 0
        _ -> True
  in psPage ps >= 1 && b >= 0 && b <= nB && okSect && okCur && okMode

-- A parity blank: nothing on it, not even a header.
blankPage :: DocModel -> PageStart -> (PageLayout, Maybe PageStart)
blankPage dm ps =
  let (w, h) = pageStartSize dm ps
      sp = pageStartSection dm ps
      next = ps { psPage = psPage ps + 1, psMode = FlowNormal, psFirstOfSect = True
                , psSectPage = fromMaybe (psSectPage ps + 1) (pnStart (spPgNum sp)) }
  in (emptyPageLayout ps w h, Just next)

-- An empty page for one of a run of breaks (this layout consumes breaks
-- through the cursor and never makes these, but a checkpoint may say so).
breakPage :: LayoutEnv -> DocModel -> PageStart -> Int -> (PageLayout, Maybe PageStart)
breakPage env dm ps k =
  let (pl, _) = fullPage env dm ps { psMode = FlowNormal, psBlock = Seq.length (dmBlocks dm), psResume = BCStart
                                   , psFootnotes = emptyFootnoteState }
      pl' = pl { layBody = [], layFootnotes = [] }
      next = ps { psPage = psPage ps + 1, psSectPage = psSectPage ps + 1, psFirstOfSect = False
                , psMode = if k > 0 then FlowPendingBreak (k - 1) else FlowNormal }
  in (pl', Just next)

-- A page with content.
fullPage :: LayoutEnv -> DocModel -> PageStart -> (PageLayout, Maybe PageStart)
fullPage env dm ps =
  let cx = mkCx env dm
      sp0 = pageStartSection dm ps
      evenP = even (psSectPage ps)
      sp = if setMirrorMargins (dmSettings dm) && evenP then sp0 { spMarL = spMarR sp0, spMarR = spMarL sp0 } else sp0
      (w, h) = (spPageW sp, spPageH sp)
      kind = pageHFKind dm ps
      HFHeights hh fh = hfHeights env (psSect ps) kind
      minBody = min (twip64PerInch `div` 2) (max 0 (h - spMarT sp - spMarB sp))
      top0 = if spFixedT sp then spMarT sp else max (spMarT sp) (spHdrDist sp + hh)
      bot0 = if spFixedB sp then h - spMarB sp else min (h - spMarB sp) (h - spFtrDist sp - fh)
      top = min top0 (max (spMarT sp) (bot0 - minBody))
      bot = max (top + minBody) bot0
      bodyW = max 1 (w - spMarL sp - spMarR sp)
      body = Box (spMarL sp) top bodyW (max 0 (bot - top))
      margin = Box (spMarL sp) (spMarT sp) bodyW (max 0 (h - spMarT sp - spMarB sp))
      refs = FloatRefs { rfPage = Box 0 0 w h, rfMargin = margin, rfColumn = body, rfParaY = top, rfLineY = top
                       , rfCharX = spMarL sp, rfEvenPage = evenP }
      nB = Seq.length (dmBlocks dm)
      pc = PCx { pcPS = ps, pcSP = sp, pcBody = body, pcRefs = refs, pcNBlk = nB }
      sect = psSect ps
      scPg = (storyCx dm sect (psSectPage ps))
      -- Headers and footers, set with the real page number.
      story msid y0 = case msid >>= \sid -> IM.lookup sid (dmHdrFtrs dm) of
        Nothing -> ([], [], [])
        Just blocks ->
          let so = layStory cx scPg blocks (0, BCStart) bodyW maxTwip64 True 1 (Just (spMarL sp, y0, refs))
              tr = translateItems (spMarL sp) y0
          in (tr (soItems so), tr (soBehind so), tr (soFront so))
      (hdrI, hdrB, hdrF) = story (hfHeader (spHdrFtr sp) kind) (spHdrDist sp)
      (ftrI, ftrB, ftrF) = story (hfFooter (spHdrFtr sp) kind) (h - spFtrDist sp - fh)
      -- Footnote numbering restarting per page.
      fprops = footProps dm sect
      ctr0 = if npRestart fprops == NrEachPage then npStart fprops else fsNextFoot (psFootnotes ps)
      pos0 = case psMode ps of
        FlowEndnotes c -> PEnd (psBlock ps) c
        _ | psBlock ps >= nB -> PDone
          | otherwise -> PBody (psBlock ps) (psResume ps)
      bodyDone = case pos0 of
        PDone -> True
        _ -> False
      run pre = runD pre []
      runD pre defer =
        let fl0 = (emptyFlow top) { flCounter = ctr0, flPre = pre, flDefer = defer
                                  , flNatTop = naturalTop dm (psBlock ps) (psResume ps) && psMode ps == FlowNormal
                                  , flExcl = [ e | ((bk, fi), bx) <- M.toList pre, Just fo <- [floatAt dm bk fi], Just e <- [exclusionOf fo bx] ] }
            fl1 = carryNotes cx dm pc fl0 (if bodyDone then bxH body else bxH body `div` 2)
            band0 = bandFor dm body (case pos0 of
                                       PBody b _ -> sectionOf dm b
                                       _ -> sect) top
        in pageFlow cx pc fl1 pos0 band0 0
      -- At most one re-flow for floats found above their anchors. If the
      -- re-flow pushes an anchor off the page, its float must not leave a
      -- hole here: a last pass keeps only the floats whose anchors stayed.
      r1@(fl1', _, _, _, _) = run M.empty
      ((flF, posF, endF, seps, bandF), reflowNote) =
        if not (flReflow fl1') then (r1, False)
        else
          let pre = M.fromList (flLog fl1')
              r2@(fl2', _, _, _, _) = run pre
              kept = M.filterWithKey (\k _ -> k `elem` flPreHit fl2') pre
              lost = [ k | k <- M.keys pre, k `notElem` flPreHit fl2' ]
          in if null lost then (r2, True) else (runD kept lost, True)
      notesF = freezeBand pc (flNotes flF) bandF
      pageBorder = pageBorderItems sp body w h (psFirstOfSect ps)
      free = max 0 (boxBottom body - nsFrozenH notesF - flY flF)
      vShift = case spVAlign sp of
        _ | length (bdCols bandF) /= 1 || bdTop bandF /= top -> 0
        PvCenter -> free `div` 2
        PvBottom -> free
        _ -> 0
      bg = [ ItRect (Box 0 0 w h) c | Just c <- [dmBackground dm] ]
      pl = PageLayout
        { layPage = psPage ps, laySect = psSect ps, laySectPage = psSectPage ps
        , layW = w, layH = h, layBodyBox = body
        , layBehind = bg ++ pageBorder ++ hdrB ++ ftrB ++ reverse (flBehind flF)
        , layHeader = hdrI, layFooter = ftrI
        , layBody = translateItems 0 vShift (reverse (flItems flF)) ++ seps
        , layFootnotes = nsFrozen notesF
        , layFront = hdrF ++ ftrF ++ reverse (flFront flF)
        , layNotes = reverse (flPNotes flF) ++ [ "float position pinned after one re-flow" | reflowNote && flReflow flF ]
                     ++ [ "too many footnotes waiting for a page; some not shown" | nsDropped notesF ] }
      next = nextStart dm ps posF endF flF notesF
  in (pl, next)

floatAt :: DocModel -> Int -> Int -> Maybe FloatObj
floatAt dm b fi = case Seq.lookup b (dmBlocks dm) of
  Just (BPar p) -> Seq.lookup fi (parFloats p)
  _ -> Nothing

pageBorderItems :: SectProps -> Box -> Twip64 -> Twip64 -> Bool -> [Item]
pageBorderItems sp body w h firstPage = case spBorders sp of
  Nothing -> []
  Just pb
    | pbFirstOnly pb && not firstPage -> []
    | pbNotFirst pb && firstPage -> []
    | otherwise ->
        let off b = bdSpace b + bdWidth b `div` 2
            (x0, y0, x1, y1)
              | pbFromText pb = ( bxX body - off (pbLeft pb), bxY body - off (pbTop pb)
                                , boxRight body + off (pbRight pb), boxBottom body + off (pbBottom pb) )
              | otherwise = (off (pbLeft pb), off (pbTop pb), w - off (pbRight pb), h - off (pbBottom pb))
            rl a b c d bd = [ ItRule (Rule a b c d bd) | borderVisible bd ]
        in rl x0 y0 x1 y0 (pbTop pb) ++ rl x0 y1 x1 y1 (pbBottom pb) ++ rl x0 y0 x0 y1 (pbLeft pb) ++ rl x1 y0 x1 y1 (pbRight pb)

-- Footnotes left over from earlier pages, at the head of the first column's
-- area, using at most @cap@ of it.
carryNotes :: Cx -> DocModel -> PCx -> Flow -> Twip64 -> Flow
carryNotes cx dm pc fl cap =
  let fs = psFootnotes (pcPS pc)
      queue = fsQueue fs
      colW = case bdCols (bandFor dm (pcBody pc) (psSect (pcPS pc)) 0) of
        ((_, cw) : _) -> cw
        [] -> bxW (pcBody pc)
      notes0 = (flNotes fl) { nsCont = Nothing, nsQueue = Seq.empty }
      full ns = nsSplit ns || nsStarted ns >= lcMaxFootnotes (cxCaps cx)
      -- The queued notes from index i on stay queued. The rest of the queue
      -- is the old one's tail ('Seq.drop'), so consecutive checkpoints
      -- share it instead of each holding a copy (plan §5.1: a small record
      -- and shared queues).
      fromQueue ns i
        | i >= Seq.length queue || full ns = ns { nsQueue = Seq.drop i queue }
        | otherwise = case tryOne ns (Right (Seq.index queue i)) of
            Just ns' -> fromQueue ns' (i + 1)
            Nothing -> ns { nsQueue = Seq.drop i queue }
      result = case fsCont fs of
        Just c -> case tryOne notes0 (Left c) of
          Just ns1 -> fromQueue ns1 0
          Nothing -> notes0 { nsCont = Just c, nsSplit = True, nsQueue = queue }
        Nothing -> fromQueue notes0 0
      -- Start one note in the first column's area, or 'Nothing' when it
      -- cannot start on this page.
      tryOne ns x =
        let area = IM.findWithDefault (Area 0 [] 0) 0 (nsAreas ns)
            sep = if arH area == 0 then sepHeight cx else arAfter area
            room = cap - arH area - sep
            (nid, num, sect, start) = case x of
              Left c -> (ncNote c, ncNumber c, ncSect c, (ncBlock c, ncResume c))
              Right q -> (qnNote q, qnNumber q, qnSect q, (0, BCStart))
            blocks = IM.findWithDefault Seq.empty nid (dmFootnotes dm)
            scN = (storyCx dm sect (psSectPage (pcPS pc)))
                    { scMark = if num > 0 then formatNumber (npFmt (footProps dm sect)) num else T.empty }
            force = arH area == 0
            so = layStory cx scN blocks start colW (max 0 room) force 1 Nothing
            isCont = case x of
              Left _ -> True
              Right _ -> False
        in if room <= 0 && not force then Nothing
           else
             let sepI = if arH area == 0 then [sepRule cx isCont colW] else []
                 area' = Area (arH area + sep + noteH so) (arItems area ++ sepI ++ translateItems 0 (arH area + sep) (soItems so)) (soH so - noteH so)
                 ns1 = ns { nsAreas = IM.insert 0 area' (nsAreas ns), nsStarted = nsStarted ns + 1 }
             in Just $ case soResume so of
                  Nothing -> ns1 { nsDone = nsDone ns1 + 1 }
                  Just (blk, rc) -> ns1 { nsCont = Just (NoteCont nid num sect blk rc), nsSplit = True }
  in fl { flNotes = result }

-- Close a band's footnote areas into the page's frozen stack.
freezeBand :: PCx -> Notes -> Band -> Notes
freezeBand pc ns band = freezeAreas (boxBottom (pcBody pc)) (bdCols band) ns

freezeAreas :: Twip64 -> [(Twip64, Twip64)] -> Notes -> Notes
freezeAreas bottom cols ns =
  let areas = IM.toList (nsAreas ns)
      colX k = maybe (fst (headOr (0, 0) cols)) fst (lookupIx k cols)
      placed = concat [ translateItems (colXOr k) (bottom - nsFrozenH ns - arH a) (arItems a) | (k, a) <- areas ]
      colXOr k = if null cols then 0 else colX k
      hMax = foldl' max 0 (map (arH . snd) areas)
  in ns { nsAreas = IM.empty, nsFrozenH = nsFrozenH ns + hMax, nsFrozen = nsFrozen ns ++ placed }
  where
    headOr d xs = case xs of
      (x : _) -> x
      [] -> d
    lookupIx k xs = case drop k xs of
      (x : _) -> Just x
      [] -> Nothing

-- The body flow of one page, band by band and column by column. Returns the
-- flow, where it stopped, why, the column separator rules, and the last band.
pageFlow :: Cx -> PCx -> Flow -> Pos -> Band -> Int -> (Flow, Pos, PEnd, [Item], Band)
pageFlow cx pc fl0 pos0 band0 col0 = loop fl0 pos0 band0 col0 [] (fl0, pos0)
  where
    dm = cxDM cx
    body = pcBody pc
    nB = pcNBlk pc
    ps = pcPS pc
    geoOf fl band col =
      let (x, w) = fromMaybe (bxX body, bxW body) (lookupCol col band)
      in Geo { gX = x, gW = w, gTop = bdTop band, gBottom = boxBottom body, gCol = col
             , gForce = bdTop band <= bxY body, gRefs = pcRefs pc, gNotes = True }
         `seq1` fl
    seq1 a _ = a
    lookupCol k band = case drop k (bdCols band) of
      (c : _) -> Just c
      [] -> Nothing
    nCols band = length (bdCols band)
    bodySc s = (storyCx dm s (psSectPage ps)) { scBody = True, scRefs = True
                                              , scGrid = gridOf s }
    gridOf s = let g = spGrid (sectAt dm s) in if dgType g /= GridNone then dgLinePitch g else 0
    -- Separators of a band down to a y.
    sepsOf band yEnd
      | bdSep band && nCols band > 1 && yEnd > bdTop band =
          [ ItRule (Rule xm (bdTop band) xm yEnd (Border BsSingle (twip64PerPt `div` 2) 0 black))
          | ((x1, w1), (x2, _)) <- zip (bdCols band) (drop 1 (bdCols band)), let xm = (x1 + w1 + x2) `div` 2 ]
      | otherwise = []

    loop fl pos band col seps start = case pos of
      PDone -> finish fl PDone EndDone band seps
      PBody b cur ->
        let s = sectionOf dm b
            (fl', stop, (b', cur')) = flowBlocks cx (bodySc s) (dmBlocks dm) (secEnd dm s) (geoOf fl band col) fl (b, cur)
        in case stop of
             SEnd -> boundary fl' s b' band col seps start
             SFull -> nextCol fl' (PBody b' cur') band col seps start True
             SColBreak -> nextCol fl' (PBody b' cur') band col seps start False
             SPageBreak -> finish fl' (PBody b' cur') EndExplicit band seps
      PEnd nb ec ->
        let (stream, esect) = endnoteStream dm nb
        in case Seq.lookup (ecNote ec) stream of
             Nothing -> afterEndnotes fl nb band col seps start
             Just se ->
               let blocks = IM.findWithDefault Seq.empty (seNote se) (dmEndnotes dm)
                   scE = (storyCx dm esect (psSectPage ps))
                           { scMark = if seNumber se > 0 then formatNumber (npFmt (endProps dm esect)) (seNumber se) else T.empty }
                   geo = geoOf fl band col
                   atStart = ecNote ec == 0 && ecBlock ec == 0 && isStartC (ecResume ec)
                   flS = if atStart && (flY fl + sepHeight cx <= effBottom geo fl || flColEmpty fl)
                           then fl { flItems = translateItems (gX geo) (flY fl) [sepRule cx False (gW geo)] ++ flItems fl
                                   , flY = flY fl + sepHeight cx, flPrev = Nothing, flAfter = 0 }
                           else fl
                   (fl', stop, (b', cur')) = flowBlocks cx scE blocks maxBound geo flS (ecBlock ec, ecResume ec)
               in case stop of
                    SEnd -> loop fl' (PEnd nb (EndnoteCursor (ecNote ec + 1) 0 BCStart)) band col seps start
                    _ -> nextCol fl' (PEnd nb (EndnoteCursor (ecNote ec) b' cur')) band col seps start True
    isStartC c = case c of
      BCStart -> True
      _ -> False

    -- A column is full or broken: the next one in the band, or the page ends.
    nextCol fl pos band col seps start natural
      | col + 1 < nCols band =
          let fl' = fl { flY = bdTop band, flColEmpty = True, flPrev = Nothing, flAfter = 0, flNatTop = natural
                       , flBandMax = max (flBandMax fl) (flY fl) }
          in loop fl' pos band (col + 1) seps start
      | otherwise = finish fl pos (if natural then EndNatural else EndExplicit) band seps

    -- The flow reached the end of section s (at block nb).
    boundary fl s nb band col seps start
      | npPos (dmEndnotePr dm) == NpSectEnd && not (Seq.null (maybe Seq.empty secEndnotes (Seq.lookup s (dmSections dm)))) =
          loop fl (PEnd nb (EndnoteCursor 0 0 BCStart)) band col seps start
      | nb >= nB && npPos (dmEndnotePr dm) == NpDocEnd && any (not . Seq.null . secEndnotes) (toList (dmSections dm)) =
          loop fl (PEnd nb (EndnoteCursor 0 0 BCStart)) band col seps start
      | otherwise = afterEndnotes fl nb band col seps start

    afterEndnotes fl nb band col seps start
      | nb >= nB = finish fl PDone EndDone band seps
      | otherwise =
          let s' = sectionOf dm nb
              sp' = sectAt dm s'
              fprops = footProps dm s'
              resetCtr f = if npRestart fprops == NrEachSect then f { flCounter = npStart fprops } else f
          in case spBreak sp' of
               SbContinuous ->
                 let (flB, yB) = closeBand fl band start
                     band' = bandFor dm body s' (yB + flAfter flB)
                     seps' = seps ++ sepsOf band yB
                     notes' = freezeAreas (boxBottom body) (bdCols band) (flNotes flB)
                     -- The new band begins below the last paragraph's space after.
                     yB' = yB + flAfter flB
                     flN = resetCtr flB { flY = yB', flNotes = notes', flColEmpty = True, flBandMax = 0
                                        , flAfter = 0, flPrev = Nothing, flNatTop = False }
                 in loop flN (PBody nb BCStart) band' 0 seps' (flN, PBody nb BCStart)
               SbNextColumn | col + 1 < nCols band ->
                 nextCol fl (PBody nb BCStart) band col seps start False
               _ -> finish fl (PBody nb BCStart) EndExplicit band seps

    -- Close a band at a continuous section break, balancing its columns.
    closeBand fl band (flStart, posStart)
      | nCols band <= 1 || setNoColumnBalance (dmSettings dm) = (fl, maxColY fl band)
      | otherwise =
          -- The unbalanced band ended the section within the height its
          -- columns used, so no trial taller than that is needed.
          let lo0 = 0
              hi0 = min (boxBottom body - bdTop band) (maxColY fl band - bdTop band + twip64PerPt)
              trial hgt =
                let bandT = band
                    body' = body { bxH = (bdTop band + hgt) - bxY body }
                    pcT = pc { pcBody = body' }
                    (flT, posT, _, _, _) = pageFlowBand cx pcT flStart { flBandMax = 0 } posStart bandT
                in (flT, endsSection posT)
              endsSection p = case p of
                PBody b _ -> b >= secEnd dm (bdSect band)
                _ -> True
              search lo hi best k
                | k <= (0 :: Int) || hi - lo <= twip64PerPt = best
                | otherwise =
                    let mid = (lo + hi) `div` 2
                        (flT, ok) = trial mid
                        -- A band that fits sets the same columns at the
                        -- height it actually used, so search below that.
                        used = max 0 (min mid (flBandMax flT - bdTop band))
                    in if ok then search lo used (Just (mid, flT)) (k - 1) else search mid hi best (k - 1)
          in case search lo0 hi0 Nothing 14 of
               Just (_, flT) -> (flT, max (bdTop band) (flBandMax flT))
               Nothing -> (fl, maxColY fl band)
    maxColY fl _ = max (flY fl) (flBandMax fl)

    finish fl pos end band seps =
      (fl, pos, end, seps ++ sepsOf band (boxBottom body - nsFrozenH (flNotes fl)), band)

-- One band only, stopping at the section's end (for balancing trials).
pageFlowBand :: Cx -> PCx -> Flow -> Pos -> Band -> (Flow, Pos, PEnd, [Item], Band)
pageFlowBand cx pc fl pos band = go fl pos 0
  where
    dm = cxDM cx
    body = pcBody pc
    go f p col = case p of
      PBody b cur ->
        let s = sectionOf dm b
            (x, w) = case drop col (bdCols band) of
              (c : _) -> c
              [] -> (bxX body, bxW body)
            geo = Geo { gX = x, gW = w, gTop = bdTop band, gBottom = boxBottom body, gCol = col
                      , gForce = True, gRefs = pcRefs pc, gNotes = True }
            sc = (storyCx dm s (psSectPage (pcPS pc))) { scBody = True, scRefs = True }
            (f', stop, (b', cur')) = flowBlocks cx sc (dmBlocks dm) (secEnd dm s) geo f (b, cur)
        in case stop of
             SEnd -> (f' { flBandMax = max (flBandMax f') (flY f') }, PBody b' cur', EndDone, [], band)
             _ | col + 1 < length (bdCols band) ->
                   go f' { flY = bdTop band, flColEmpty = True, flPrev = Nothing, flAfter = 0, flNatTop = True
                         , flBandMax = max (flBandMax f') (flY f') } (PBody b' cur') (col + 1)
               | otherwise -> (f', PBody b' cur', EndNatural, [], band)
      _ -> (f, p, EndDone, [], band)

-- The next page's checkpoint.
nextStart :: DocModel -> PageStart -> Pos -> PEnd -> Flow -> Notes -> Maybe PageStart
nextStart dm ps pos _ fl ns =
  let nB = Seq.length (dmBlocks dm)
      fs = FootnoteState { fsCont = nsCont ns, fsQueue = nsQueue ns
                         , fsDone = fsDone (psFootnotes ps) + nsDone ns, fsNextFoot = flCounter fl }
      pending = isJust (nsCont ns) || not (Seq.null (nsQueue ns))
      ord b c = max (psParOrd ps) (fromMaybe (psParOrd ps) (parOrdAt dm b c))
      base = ps { psPage = psPage ps + 1, psFootnotes = fs }
  in case pos of
       PBody b cur ->
         let s' = sectionOf dm b
             sp' = sectAt dm s'
             first = s' /= psSect ps
             numbered = if first then fromMaybe (psSectPage ps + 1) (pnStart (spPgNum sp')) else psSectPage ps + 1
             fprops = footProps dm s'
             -- The counter restarts where the section's first block starts a
             -- page; a continuous section that began part-way down this page
             -- already restarted it there ('resetCtr').
             sectStart = isStartC cur && b == maybe (-1) secStart (Seq.lookup s' (dmSections dm))
             fs' = if first && sectStart && npRestart fprops == NrEachSect then fs { fsNextFoot = npStart fprops } else fs
             parity = case spBreak sp' of
               SbEvenPage -> Just True
               SbOddPage -> Just False
               _ -> Nothing
             needBlank = first && isStartC cur && b == maybe (-1) secStart (Seq.lookup s' (dmSections dm))
                         && case (parity, pnStart (spPgNum sp')) of
                              (Just wantEven, Nothing) -> even numbered /= wantEven
                              _ -> False
         in Just base { psSect = s', psBlock = b, psResume = cur, psParOrd = ord b cur, psFootnotes = fs'
                      , psMode = if needBlank then FlowPendingBlank else FlowNormal
                      , psFirstOfSect = first && not needBlank
                      , psSectPage = if needBlank then psSectPage ps + 1 else numbered }
       PEnd nb ec ->
         let (_, es) = endnoteStream dm nb
         in Just base { psSect = es, psBlock = nb, psResume = BCStart, psParOrd = ord nb BCStart
                      , psMode = FlowEndnotes ec, psFirstOfSect = False, psSectPage = psSectPage ps + 1 }
       PDone
         | pending -> Just base { psSect = max 0 (Seq.length (dmSections dm) - 1), psBlock = nB, psResume = BCStart
                                , psParOrd = dmParCount dm, psMode = FlowNormal, psFirstOfSect = False
                                , psSectPage = psSectPage ps + 1 }
         | otherwise -> Nothing
  where
    isStartC c = case c of
      BCStart -> True
      _ -> False

------------------------------------------------------------------------------
-- Text boxes

-- | Lay a text box's blocks out in one tall column (the block-layout
-- callback of "Cmedit.DocxDraw"): items relative to the column's top-left,
-- the height the content needs, and notes. No floats wrap, no footnotes,
-- breaks are line breaks. A non-wrapping box sets each paragraph on one
-- line, aligned against the width.
layoutBox :: LayoutEnv -> DocModel -> Int -> Twip64 -> Bool -> Maybe Color -> Seq Block -> ([Item], Twip64, [String])
layoutBox env dm depth w wrap bg blocks
  | depth > maxShapeNestDepth = ([], 0, ["text boxes nested too deeply"])
  | otherwise =
      let cx = mkCx env dm
          sc = (storyCx dm 0 1) { scBg = bg, scNoWrap = not wrap, scDepth = depth }
          (blocks', cut) = capBoxText maxBoxChars blocks
          so = layStory cx sc blocks' (0, BCStart) (max 1 w) maxTwip64 True 1 Nothing
      in (soBehind so ++ soItems so ++ soFront so, soH so
         , soNotes so ++ [ "a text box with too much text was cut" | cut ])

-- Keep at most @budget@ characters of a text box's text (in reading order),
-- cutting the paragraph that crosses the limit and dropping what follows; a
-- table that does not fit whole is dropped. Whether anything was cut.
capBoxText :: Int -> Seq Block -> (Seq Block, Bool)
capBoxText budget0 blocks = go budget0 (toList blocks) []
  where
    go _ [] acc = (Seq.fromList (reverse acc), False)
    go budget (b : rest) acc = case b of
      BPar p ->
        let (inls, left, cutHere) = capInlines budget (toList (parInlines p))
            b' = BPar p { parInlines = Seq.fromList inls }
        in if cutHere then (Seq.fromList (reverse (b' : acc)), True) else go left rest (b' : acc)
      BTable _ ->
        let n = foldBlocks (Visit (\a _ t -> a + T.length t) (\a _ -> a)) 0 (Seq.singleton b)
        in if n > budget then (Seq.fromList (reverse acc), True) else go (budget - n) rest (b : acc)
    capInlines budget inls = case inls of
      [] -> ([], budget, False)
      (i : more) -> case i of
        IRun rp t
          | T.length t > budget -> ([ IRun rp (T.take budget t) | budget > 0 ], 0, True)
          | otherwise -> let (r, l, c) = capInlines (budget - T.length t) more in (i : r, l, c)
        _ | budget <= 0 -> ([], 0, True)
          | otherwise -> let (r, l, c) = capInlines (budget - 1) more in (i : r, l, c)
