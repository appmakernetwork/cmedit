{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE OverloadedStrings #-}
-- | Mixed-size proportional prose editing engine (plan 0049 Phase 3):
-- shapes and rasterises proportional prose and Markdown lines (headings
-- H1–H6, bold, italic, inline code pills, links, strikethrough, blockquotes,
-- bullet/numbered lists, fenced code blocks, horizontal rules) by reusing
-- "Cmedit.TextShape" (GPOS/kern-aware shaping & cluster mapping) and
-- "Cmedit.GlyphCache" ('GlyphPhases' 4-phase quarter-pixel coverage masks).
--
-- Design invariants:
--
-- * __Single source of truth for geometry & hit-testing.__ 'layoutProseLineWith'
--   and 'wrapProseLayout' produce both the shaped glyph runs and exact
--   @col <-> xPx@ mappings ('proseColToX' / 'proseXToCol' /
--   'proseVisualColToX' / 'proseVisualXToCol'), so the bar cursor, selection
--   rectangle, and pixel mouse clicks ('proseHitTest') agree to the sub-pixel
--   even inside mixed-size Markdown headings, inline code pills, wrapped
--   paragraphs, horizontally scrolled lines, and live-preview syntax hiding.
-- * __Bounded multi-size glyph cache.__ 'ProseGlyphCache' keeps at most
--   'maxProseCacheSlots' (16) active @(faceKey, ppem, oblique)@ phase tables
--   (covering all 4 styles of CMeDit Fine and CMeDit Mono plus up to
--   'maxProseFallbacks' system fallback faces for CJK/emoji/symbols), each capped at
--   'maxProseCacheGlyphs' (256) glyphs, cleared wholesale on wipe or leaving
--   prose mode.
-- * __Collision-free content-addressed strips.__ 'ProseStripKey' pairs a
--   64-bit FNV-1a digest with exact line text, metrics, palette, live-preview
--   flag, horizontal scroll, wrap row index, fallback face IDs, selection, and
--   cursor state so scrolling moves placements with zero re-uploads.
module Cmedit.ProseStrip
  ( -- * Line kinds & metrics
    ProseLineKind(..)
  , ProseMetrics(..)
  , ProsePalette(..)
  , proseMetrics
  , proseLineKind
  , proseLineHeight
  , isMarkdownPath
  , inFenceAt
    -- * Markdown inline parsing, shaping & proportional word-wrap
  , ProseSpan(..)
  , parseProseSpans
  , ShapedProseGlyph(..)
  , CodePillRect(..)
  , ProseLayout(..)
  , ProseVisualRow(..)
  , maxProseFallbacks
  , fineCacheKey
  , fineBoldCacheKey
  , fineItalicCacheKey
  , fineBoldItalicCacheKey
  , monoCacheKey
  , monoBoldCacheKey
  , monoItalicCacheKey
  , monoBoldItalicCacheKey
  , proseFaceTableWith
  , layoutProseLine
  , layoutProseLineWith
  , singleProseVisualRow
  , wrapProseLayout
  , proseColToX
  , proseXToCol
  , proseVisualColToX
  , proseVisualXToCol
  , proseVisualRowForCol
    -- * Bounded multi-ppem quarter-pixel glyph cache
  , ProseGlyphCache
  , emptyProseGlyphCache
  , proseGlyphCacheSize
  , maxProseCacheSlots
  , maxProseCacheGlyphs
    -- * Content-addressed strip keys & rasterisation
  , ProseStripKey(..)
  , maxProseStripPixels
  , buildProseStripKey
  , buildProseStripKeyWith
  , renderProseStrip
  , renderProseStripWith
  ) where

import Control.Monad (forM_, when)
import Control.Monad.ST (runST)
import Data.Bits (xor, shiftR, (.&.))
import qualified Data.ByteString as BS
import qualified Data.ByteString.Internal as BI
import Data.Char (isDigit, ord, toLower)
import Data.List (foldl', sortOn)
import qualified Data.IntMap.Strict as IM
import qualified Data.IntSet as IS
import qualified Data.Map.Strict as M
import Data.Maybe (isNothing, fromMaybe)
import Data.Text (Text)
import qualified Data.Text as T
import Data.Word (Word64, Word8)
import Foreign.Ptr (Ptr)
import System.FilePath (takeExtension)

import Cmedit.DocModel
  ( FontHint(..), RunFonts(..), RunProps(..), defaultRunProps )
import Cmedit.FineFont (fineBoldFont, fineBoldItalicFont, fineFont, fineItalicFont, rowBaseline)
import Cmedit.Font (glyphPath, Font, fontUnitsPerEm, glyphHinter)
import Cmedit.Geom (Affine(..))
import Cmedit.GlyphCache
  ( GlyphPhases(..), blitGlyphMaskClipped, drawRoundedRectRGBA, fillRGBA
  , fillRectRGBA, fitsPixelCap, pickPhase, rasterGlyphMaskST, snapQuarterPx )
import Cmedit.Raster (defaultBudget)
import Cmedit.RasterCore (newEnv)
import Cmedit.TextBuffer (Buffer, getLine', lineCount)
import Cmedit.TextShape
  ( DocFace(..), FaceId(..), FaceTable(..), GlyphRun(..), ShapedGlyph(..)
  , mkFaceKey, shapeRun )
import Cmedit.TextStrip (StripCursor(..), drawUndercurl, monoBoldFont, monoBoldItalicFont, monoFont, monoItalicFont)

type RGB8 = (Word8, Word8, Word8)

------------------------------------------------------------------------------
-- Line classification, metrics & palette

-- | Structural kind of a single line in Prose View.
data ProseLineKind
  = PlNormal
  | PlH1
  | PlH2
  | PlH3
  | PlH4
  | PlCodeBlock
  | PlFenceDelim
  | PlBlockquote
  | PlBullet
  | PlRule
  deriving (Eq, Ord, Show, Enum, Bounded)

-- | Pixel metrics for Prose View derived from the active graphical cell size.
data ProseMetrics = ProseMetrics
  { pmBasePpem  :: !Int   -- ^ Base prose ppem for CMeDit Fine.
  , pmCodePpem  :: !Int   -- ^ Inline/block code ppem for CMeDit Mono.
  , pmBaseH     :: !Int   -- ^ Base line height in pixels.
  , pmGutterW   :: !Int   -- ^ Gutter pixel width (0 when line numbers off).
  , pmPadX      :: !Int   -- ^ Horizontal inner margin before prose text (px).
  , pmStripW    :: !Int   -- ^ Total strip width in pixels (gutter + prose).
  , pmStrokePx  :: !Int   -- ^ Rule/underline thickness in pixels (1..3).
  } deriving (Eq, Ord, Show)

-- | Resolved theme colours for Prose View.
data ProsePalette = ProsePalette
  { ppBg        :: !RGB8
  , ppFg        :: !RGB8
  , ppHeading   :: !RGB8
  , ppAccent    :: !RGB8
  , ppDim       :: !RGB8
  , ppCodeFg    :: !RGB8
  , ppCodeBg    :: !RGB8
  , ppQuoteFg   :: !RGB8
  , ppQuoteBar  :: !RGB8
  , ppSelBg     :: !RGB8
  , ppGutterFg  :: !RGB8
  , ppGutterCur :: !RGB8
  , ppRuleCol   :: !RGB8
  } deriving (Eq, Ord, Show)

-- | Compute 'ProseMetrics' from graphical cell @(gCw, gCh)@, gutter columns,
-- and total viewport width in pixels.
proseMetrics :: Int -> Int -> Int -> Int -> ProseMetrics
proseMetrics !gCw !gCh !gutterCols !stripWPx =
  let !baseH    = max 14 (round (fromIntegral gCh * (1.15 :: Double)))
      !basePpem = max 10 (min 56 (round (fromIntegral gCh * (0.76 :: Double))))
      !codePpem = max 9  (min 52 (round (fromIntegral gCh * (0.68 :: Double))))
      !gutW     = max 0 (gutterCols * gCw)
      !padX     = max 6 (gCw `div` 2)
      !stroke   = max 1 (min 3 (gCh `div` 14))
  in ProseMetrics
       { pmBasePpem = basePpem
       , pmCodePpem = codePpem
       , pmBaseH    = baseH
       , pmGutterW  = gutW
       , pmPadX     = padX
       , pmStripW   = max 1 stripWPx
       , pmStrokePx = stroke
       }

-- | Line height in pixels for a given 'ProseLineKind'.
proseLineHeight :: ProseMetrics -> ProseLineKind -> Int
proseLineHeight pm = \case
  PlH1         -> max (pmBaseH pm + 4) (round (fromIntegral (pmBaseH pm) * (1.72 :: Double)))
  PlH2         -> max (pmBaseH pm + 2) (round (fromIntegral (pmBaseH pm) * (1.46 :: Double)))
  PlH3         -> max (pmBaseH pm + 1) (round (fromIntegral (pmBaseH pm) * (1.24 :: Double)))
  PlH4         -> max (pmBaseH pm)     (round (fromIntegral (pmBaseH pm) * (1.12 :: Double)))
  PlCodeBlock  -> pmBaseH pm
  PlFenceDelim -> pmBaseH pm
  PlBlockquote -> pmBaseH pm
  PlBullet     -> pmBaseH pm
  PlRule       -> pmBaseH pm
  PlNormal     -> pmBaseH pm

-- | Font ppem for a given 'ProseLineKind'.
kindPpem :: ProseMetrics -> ProseLineKind -> Int
kindPpem pm = \case
  PlH1         -> min 64 (round (fromIntegral (pmBasePpem pm) * (1.55 :: Double)))
  PlH2         -> min 56 (round (fromIntegral (pmBasePpem pm) * (1.34 :: Double)))
  PlH3         -> min 48 (round (fromIntegral (pmBasePpem pm) * (1.16 :: Double)))
  PlH4         -> min 44 (round (fromIntegral (pmBasePpem pm) * (1.06 :: Double)))
  PlCodeBlock  -> pmCodePpem pm
  PlFenceDelim -> pmCodePpem pm
  _            -> pmBasePpem pm

-- | Does a file path have a Markdown extension (enabling rich Markdown
-- headings/inline formatting)? Plain text files still get clean proportional
-- CMeDit Fine typography.
isMarkdownPath :: Maybe FilePath -> Bool
isMarkdownPath Nothing = False
isMarkdownPath (Just p) =
  let ext = map toLower (takeExtension p)
  in ext `elem` [".md", ".markdown", ".mdown", ".mkd", ".mdx"]

-- | Bounded lookback (at most 256 lines) to tell whether line @li@ sits inside
-- a triple-backtick or triple-tilde fenced code block.
inFenceAt :: Buffer -> Int -> Bool
inFenceAt buf !li
  | li <= 0 = False
  | otherwise =
      let !n   = lineCount buf
          !lim = min (li - 1) (n - 1)
          !lo  = max 0 (lim - 255)
          go !i !open
            | i > lim   = open
            | otherwise =
                let ln = T.stripStart (getLine' i buf)
                    isF = T.isPrefixOf "```" ln || T.isPrefixOf "~~~" ln
                in go (i + 1) (if isF then not open else open)
      in go lo False

-- | Classify a single line for Prose View.
proseLineKind :: Bool -> Bool -> Text -> ProseLineKind
proseLineKind !isMd !inFence !line
  | not isMd = PlNormal
  | isFence  = PlFenceDelim
  | inFence  = PlCodeBlock
  | isRule   = PlRule
  | T.isPrefixOf "# " stripped      = PlH1
  | T.isPrefixOf "## " stripped     = PlH2
  | T.isPrefixOf "### " stripped    = PlH3
  | T.isPrefixOf "#### " stripped || T.isPrefixOf "##### " stripped
      || T.isPrefixOf "###### " stripped = PlH4
  | T.isPrefixOf "> " stripped || stripped == ">" = PlBlockquote
  | isBullet stripped               = PlBullet
  | otherwise                       = PlNormal
  where
    stripped = T.stripStart line
    isFence  = T.isPrefixOf "```" stripped || T.isPrefixOf "~~~" stripped
    isRule   =
      let s = T.filter (/= ' ') stripped
      in T.length s >= 3
         && (T.all (== '-') s || T.all (== '*') s || T.all (== '_') s)
    isBullet s =
      T.isPrefixOf "- " s || T.isPrefixOf "* " s || T.isPrefixOf "+ " s
      || isOrderedBullet s
    isOrderedBullet s =
      let (digs, rest) = T.span isDigit s
      in not (T.null digs) && T.length digs <= 4
         && (T.isPrefixOf ". " rest || T.isPrefixOf ") " rest)

------------------------------------------------------------------------------
-- Markdown inline span parser

-- | One styled span within a line, carrying exact character offsets into the
-- underlying buffer line so every character remains editable and clickable.
data ProseSpan = ProseSpan
  { psStart     :: !Int    -- ^ Start character offset in the line.
  , psText      :: !Text   -- ^ Span slice.
  , psMono      :: !Bool   -- ^ Render in CMeDit Mono (inline/block code).
  , psBold      :: !Bool   -- ^ Bold weight (true Bold face, synthetic fallback on system faces).
  , psItalic    :: !Bool   -- ^ Italic style (true Italic face, synthetic 12° oblique on system faces).
  , psDim       :: !Bool   -- ^ Muted syntax delimiter (@#@, @**@, @`@, @(url)@).
  , psSyntax    :: !Bool   -- ^ Collapsible Markdown delimiter hidden on non-cursor lines when live-preview is on.
  , psAccent    :: !Bool   -- ^ Link / heading accent colour.
  , psUnderline :: !Bool
  , psStrike    :: !Bool
  , psCodePill  :: !Bool   -- ^ Draw soft rounded code pill behind span.
  } deriving (Eq, Show)

mkSpan :: Int -> Text -> ProseSpan
mkSpan !st !t = ProseSpan st t False False False False False False False False False

-- | Parse inline Markdown spans (or a single proportional span for plain text)
-- covering every character @0 .. T.length line - 1@ in exact order with no
-- dropped characters, so editing syntax delimiters always stays visible and
-- accurately positioned.
parseProseSpans :: Bool -> ProseLineKind -> Text -> [ProseSpan]
parseProseSpans !isMd !kind !line
  | T.null line = []
  | not isMd = [mkSpan 0 line]
  | kind == PlCodeBlock =
      [(mkSpan 0 line) { psMono = True }]
  | kind == PlFenceDelim =
      [(mkSpan 0 line) { psMono = True, psDim = True }]
  | kind == PlRule =
      [(mkSpan 0 line) { psDim = True }]
  | kind `elem` [PlH1, PlH2, PlH3, PlH4] =
      let (ws, rest0)     = T.span (== ' ') line
          (hashes, rest1) = T.span (== '#') rest0
          (sp, body)      = T.span (== ' ') rest1
          prefLen         = T.length ws + T.length hashes + T.length sp
          pref            = T.take prefLen line
          prefSpan        = [ (mkSpan 0 pref) { psBold = True, psDim = True, psSyntax = True } | not (T.null pref) ]
          bodySpans       = map (\s -> s { psBold = True, psAccent = True }) (parseInline prefLen body)
      in prefSpan ++ bodySpans
  | kind == PlBlockquote =
      let (ws, rest0) = T.span (== ' ') line
          (gt, rest1) = T.span (== '>') rest0
          (sp, body)  = T.span (== ' ') rest1
          prefLen     = T.length ws + T.length gt + T.length sp
          pref        = T.take prefLen line
          prefSpan    = [ (mkSpan 0 pref) { psDim = True, psSyntax = True } | not (T.null pref) ]
          bodySpans   = map (\s -> s { psItalic = True }) (parseInline prefLen body)
      in prefSpan ++ bodySpans
  | kind == PlBullet =
      let (ws, rest0) = T.span (== ' ') line
          (mark, rest1) = case T.uncons rest0 of
            Just (c, r) | c `elem` ("-*+" :: String) -> (T.singleton c, r)
            _ -> let (d, r0) = T.span isDigit rest0
                 in (d <> T.take 1 r0, T.drop 1 r0)
          (sp, body)  = T.span (== ' ') rest1
          prefLen     = T.length ws + T.length mark + T.length sp
          pref        = T.take prefLen line
          prefSpan    = [ (mkSpan 0 pref) { psBold = True, psAccent = True } | not (T.null pref) ]
      in prefSpan ++ parseInline prefLen body
  | otherwise = parseInline 0 line

-- Linear-time single-pass inline Markdown scanner: handles `code`, **bold**,
-- __bold__, ~~strike~~, *italic*, _italic_, and [label](url). Unclosed
-- delimiters emit as normal text with zero backtracking blowup.
parseInline :: Int -> Text -> [ProseSpan]
parseInline !baseOff = go baseOff
  where
    go !_ t | T.null t = []
    go !off t
      -- Inline code: `...`
      | T.isPrefixOf "`" t =
          let rest = T.drop 1 t
              (inner, after) = T.break (== '`') rest
          in if not (T.null inner) && T.isPrefixOf "`" after
               then let !nIn = T.length inner
                    in (mkSpan off "`") { psMono = True, psDim = True, psSyntax = True, psCodePill = True }
                     : (mkSpan (off + 1) inner) { psMono = True, psCodePill = True }
                     : (mkSpan (off + 1 + nIn) "`") { psMono = True, psDim = True, psSyntax = True, psCodePill = True }
                     : go (off + 2 + nIn) (T.drop 1 after)
               else emitPlain off "`" (T.drop 1 t)
      -- Bold + Italic: ***...*** or ___...___
      | T.isPrefixOf "***" t || T.isPrefixOf "___" t =
          let delim = T.take 3 t
              rest  = T.drop 3 t
              (inner, after) = T.breakOn delim rest
          in if not (T.null inner) && T.isPrefixOf delim after
               then let !nIn = T.length inner
                    in (mkSpan off delim) { psDim = True, psSyntax = True }
                     : (mkSpan (off + 3) inner) { psBold = True, psItalic = True }
                     : (mkSpan (off + 3 + nIn) delim) { psDim = True, psSyntax = True }
                     : go (off + 6 + nIn) (T.drop 3 after)
               else emitPlain off delim rest
      -- Bold: **...** or __...__
      | T.isPrefixOf "**" t || T.isPrefixOf "__" t =
          let delim = T.take 2 t
              rest  = T.drop 2 t
              (inner, after) = T.breakOn delim rest
          in if not (T.null inner) && T.isPrefixOf delim after
               then let !nIn = T.length inner
                    in (mkSpan off delim) { psDim = True, psSyntax = True }
                     : (mkSpan (off + 2) inner) { psBold = True }
                     : (mkSpan (off + 2 + nIn) delim) { psDim = True, psSyntax = True }
                     : go (off + 4 + nIn) (T.drop 2 after)
               else emitPlain off delim rest
      -- Strikethrough: ~~...~~
      | T.isPrefixOf "~~" t =
          let rest = T.drop 2 t
              (inner, after) = T.breakOn "~~" rest
          in if not (T.null inner) && T.isPrefixOf "~~" after
               then let !nIn = T.length inner
                    in (mkSpan off "~~") { psDim = True, psSyntax = True }
                     : (mkSpan (off + 2) inner) { psStrike = True }
                     : (mkSpan (off + 2 + nIn) "~~") { psDim = True, psSyntax = True }
                     : go (off + 4 + nIn) (T.drop 2 after)
               else emitPlain off "~~" rest
      -- Italic: *...* or _..._
      | T.isPrefixOf "*" t || T.isPrefixOf "_" t =
          let c = T.index t 0
              delim = T.singleton c
              rest = T.drop 1 t
              (inner, after) = T.break (== c) rest
          in if not (T.null inner) && T.isPrefixOf delim after
                && T.index inner 0 /= ' '
               then let !nIn = T.length inner
                    in (mkSpan off delim) { psDim = True, psSyntax = True }
                     : (mkSpan (off + 1) inner) { psItalic = True }
                     : (mkSpan (off + 1 + nIn) delim) { psDim = True, psSyntax = True }
                     : go (off + 2 + nIn) (T.drop 1 after)
               else emitPlain off delim rest
      -- Link: [label](url)
      | T.isPrefixOf "[" t =
          let rest = T.drop 1 t
              (label, afterLbl) = T.break (== ']') rest
          in if not (T.null label) && T.isPrefixOf "](" afterLbl
               then let urlRest = T.drop 2 afterLbl
                        (url, afterUrl) = T.break (== ')') urlRest
                    in if T.isPrefixOf ")" afterUrl
                         then let !nL = T.length label
                                  !nU = T.length url
                              in (mkSpan off "[") { psDim = True, psSyntax = True }
                               : (mkSpan (off + 1) label) { psAccent = True, psUnderline = True }
                               : (mkSpan (off + 1 + nL) ("](" <> url <> ")")) { psDim = True, psSyntax = True }
                               : go (off + 4 + nL + nU) (T.drop 1 afterUrl)
                         else emitPlain off "[" rest
               else emitPlain off "[" rest
      | otherwise =
          let (plain, rest) = T.break (\ch -> ch == '`' || ch == '*' || ch == '_' || ch == '~' || ch == '[') t
          in if T.null plain
               then emitPlain off (T.take 1 t) (T.drop 1 t)
               else mkSpan off plain : go (off + T.length plain) rest

    emitPlain !off !tok !rest = mkSpan off tok : go (off + T.length tok) rest

------------------------------------------------------------------------------
-- TextShape integration (embedded 4-style Fine + Mono + system fallbacks)

fineFaceId, monoFaceId, fineBoldFaceId, fineItalicFaceId, fineBoldItalicFaceId
  , monoBoldFaceId, monoItalicFaceId, monoBoldItalicFaceId :: FaceId
fineFaceId           = FaceId 0
monoFaceId           = FaceId 1
fineBoldFaceId       = FaceId 2
fineItalicFaceId     = FaceId 3
fineBoldItalicFaceId = FaceId 4
monoBoldFaceId       = FaceId 5
monoItalicFaceId     = FaceId 6
monoBoldItalicFaceId = FaceId 7

fallbackBaseFaceId :: Int
fallbackBaseFaceId = 8

isRealBoldFace, isRealItalicFace, isEmbeddedMonoFace :: FaceId -> Bool
isRealBoldFace (FaceId i)     = i == 2 || i == 4 || i == 5 || i == 7
isRealItalicFace (FaceId i)   = i == 3 || i == 4 || i == 6 || i == 7
isEmbeddedMonoFace (FaceId i) = i == 1 || i == 5 || i == 6 || i == 7

-- | Reserved negative cache face keys for all 8 embedded CMeDit Fine and
-- CMeDit Mono style faces (disjoint from positive system font-provider keys).
monoCacheKey, fineCacheKey, fineBoldCacheKey, fineItalicCacheKey, fineBoldItalicCacheKey
  , monoBoldCacheKey, monoItalicCacheKey, monoBoldItalicCacheKey :: Int
monoCacheKey           = -1
fineCacheKey           = -2
fineBoldCacheKey       = -3
fineItalicCacheKey     = -4
fineBoldItalicCacheKey = -5
monoBoldCacheKey       = -6
monoItalicCacheKey     = -7
monoBoldItalicCacheKey = -8

-- | Maximum system fallback faces consulted for codepoints absent from
-- CMeDit Fine / CMeDit Mono (CJK, emoji, symbols).
maxProseFallbacks :: Int
maxProseFallbacks = 4

-- | Build a 'FaceTable' wrapping our embedded 4-style @CMeDit Fine@ and
-- @CMeDit Mono@ families plus up to 'maxProseFallbacks' system fallback faces
-- for "Cmedit.TextShape"'s 'shapeRun'.
proseFaceTableWith :: [(Int, Font)] -> FaceTable
proseFaceTableWith fbs0 =
  let fbs = take maxProseFallbacks fbs0
      optFace !idx !b !it mF = case mF of
        Just f  -> [(idx, DocFace (FaceId idx) f idx b it False Nothing 0)]
        Nothing -> []
      builtinEntries = concat
        [ optFace 0 False False fineFont
        , optFace 1 False False monoFont
        , optFace 2 True  False fineBoldFont
        , optFace 3 False True  fineItalicFont
        , optFace 4 True  True  fineBoldItalicFont
        , optFace 5 True  False monoBoldFont
        , optFace 6 False True  monoItalicFont
        , optFace 7 True  True  monoBoldItalicFont
        ]
      fbEntries =
        [ (i, DocFace (FaceId i) f i False False False Nothing 0)
        | (i, (_, f)) <- zip [fallbackBaseFaceId ..] fbs ]
      facesMap = IM.fromList (builtinEntries ++ fbEntries)
      present ids = [ fid | fid@(FaceId i) <- ids, IM.member i facesMap ]
      fbIds     = [ FaceId i | (i, _) <- zip [fallbackBaseFaceId ..] fbs ]
      fineReg   = present [fineFaceId, monoFaceId] ++ fbIds
      fineBld   = present [fineBoldFaceId, fineFaceId, monoBoldFaceId, monoFaceId] ++ fbIds
      fineItl   = present [fineItalicFaceId, fineFaceId, monoItalicFaceId, monoFaceId] ++ fbIds
      fineBI    = present [fineBoldItalicFaceId, fineBoldFaceId, fineItalicFaceId, fineFaceId, monoBoldItalicFaceId, monoFaceId] ++ fbIds
      monoReg   = present [monoFaceId, fineFaceId] ++ fbIds
      monoBld   = present [monoBoldFaceId, monoFaceId, fineBoldFaceId, fineFaceId] ++ fbIds
      monoItl   = present [monoItalicFaceId, monoFaceId, fineItalicFaceId, fineFaceId] ++ fbIds
      monoBI    = present [monoBoldItalicFaceId, monoBoldFaceId, monoItalicFaceId, monoFaceId, fineBoldItalicFaceId, fineFaceId] ++ fbIds
      chains = M.fromList
        [ (mkFaceKey "cmedit fine" False False, fineReg)
        , (mkFaceKey "cmedit fine" True  False, fineBld)
        , (mkFaceKey "cmedit fine" False True,  fineItl)
        , (mkFaceKey "cmedit fine" True  True,  fineBI)
        , (mkFaceKey "cmedit mono" False False, monoReg)
        , (mkFaceKey "cmedit mono" True  False, monoBld)
        , (mkFaceKey "cmedit mono" False True,  monoItl)
        , (mkFaceKey "cmedit mono" True  True,  monoBI)
        ]
  in FaceTable
       { ftFaces      = facesMap
       , ftChains     = chains
       , ftLastResort = fineReg
       , ftVersion    = 1
       , ftNotes      = []
       }

-- | Fast zero-fallback CAF 'FaceTable' (embedded Fine + Mono style families).
proseFaceTable :: FaceTable
proseFaceTable = proseFaceTableWith []
{-# NOINLINE proseFaceTable #-}

-- Map a 'FaceId' returned by 'proseFaceTableWith' to its stable cache key.
faceIdToCacheKey :: [(Int, Font)] -> FaceId -> Int
faceIdToCacheKey fbs (FaceId i) = case i of
  0 -> fineCacheKey
  1 -> monoCacheKey
  2 -> fineBoldCacheKey
  3 -> fineItalicCacheKey
  4 -> fineBoldItalicCacheKey
  5 -> monoBoldCacheKey
  6 -> monoItalicCacheKey
  7 -> monoBoldItalicCacheKey
  _ | i >= fallbackBaseFaceId ->
        case drop (i - fallbackBaseFaceId) fbs of
          ((fk, _) : _) -> fk
          []            -> fineCacheKey
    | otherwise -> fineCacheKey

-- Resolve a cache face key back to its 'Font'.
lookupProseFont :: [(Int, Font)] -> Int -> Maybe Font
lookupProseFont fbs !fk
  | fk == fineCacheKey           = fineFont
  | fk == monoCacheKey           = monoFont
  | fk == fineBoldCacheKey       = fineBoldFont
  | fk == fineItalicCacheKey     = fineItalicFont
  | fk == fineBoldItalicCacheKey = fineBoldItalicFont
  | fk == monoBoldCacheKey       = monoBoldFont
  | fk == monoItalicCacheKey     = monoItalicFont
  | fk == monoBoldItalicCacheKey = monoBoldItalicFont
  | otherwise                    = lookup fk fbs

-- | Build 'RunProps' for 'TextShape.shapeRun' at exact pixel @ppem@:
-- @rpSizeHp = 2 * ppem@ gives @emSize = 1280 * ppem@ layout units, so
-- @fromIntegral sgAdv / 1280.0@ is the exact pixel advance including GPOS
-- and legacy pair kerning!
proseRunProps :: Bool -> Int -> Bool -> Bool -> RunProps
proseRunProps !isMono !ppem !bold !ital =
  let fam = if isMono then "cmedit mono" else "cmedit fine"
  in defaultRunProps
       { rpFonts  = RunFonts fam fam fam fam HintDefault
       , rpSizeHp = max 2 (2 * ppem)
       , rpBold   = bold
       , rpItalic = ital
       , rpKernHp = 2  -- enable pair kerning at all sizes >= 1 pt
       }

------------------------------------------------------------------------------
-- Shaped line layout, proportional word-wrap & pixel <-> column mapping

-- | One positioned glyph in a laid-out prose line.
data ShapedProseGlyph = ShapedProseGlyph
  { spgX         :: !Double
  , spgAdv       :: !Double
  , spgCol       :: !Int     -- ^ Character offset in the buffer line.
  , spgChars     :: !Int     -- ^ Cluster character count.
  , spgGid       :: !Int
  , spgFaceKey   :: !Int     -- ^ Cache key: -2 Fine, -1 Mono, or fallback font key.
  , spgMono      :: !Bool    -- ^ True -> inline/block code styling.
  , spgPpem      :: !Int
  , spgBold      :: !Bool
  , spgItalic    :: !Bool
  , spgDim       :: !Bool
  , spgAccent    :: !Bool
  , spgUnderline :: !Bool
  , spgStrike    :: !Bool
  , spgCodePill  :: !Bool
  } deriving (Eq, Show)

-- | Pill span rectangle for inline code background drawing.
data CodePillRect = CodePillRect !Double !Double
  deriving (Eq, Show)

-- | Full shaped layout of a single prose line.
data ProseLayout = ProseLayout
  { plKind    :: !ProseLineKind
  , plHeight  :: !Int
  , plPpem    :: !Int
  , plOriginX :: !Double             -- ^ Leftmost text X in pixels (gutter + pad + quoteIndent).
  , plGlyphs  :: ![ShapedProseGlyph]
  , plPills   :: ![CodePillRect]
  , plEndX    :: !Double             -- ^ X position immediately after last glyph.
  , plLineLen :: !Int                -- ^ Total character count of the line.
  } deriving (Eq, Show)

-- | One visual row of a (possibly soft-wrapped) prose line.
data ProseVisualRow = ProseVisualRow
  { pvrIndex    :: !Int               -- ^ 0-based visual row index within the buffer line.
  , pvrColStart :: !Int               -- ^ Inclusive first buffer character column on this row.
  , pvrColEnd   :: !Int               -- ^ Exclusive end column (inclusive line length on last row).
  , pvrOriginX  :: !Double            -- ^ Leftmost text X in pixels.
  , pvrEndX     :: !Double            -- ^ X position immediately after last glyph on this row.
  , pvrGlyphs   :: ![ShapedProseGlyph]
  , pvrPills    :: ![CodePillRect]
  } deriving (Eq, Show)

-- | Shape and lay out one buffer line using embedded Fine + Mono with raw
-- delimiters visible (convenience wrapper over 'layoutProseLineWith').
layoutProseLine :: ProseMetrics -> Bool -> Bool -> Text -> ProseLayout
layoutProseLine pm = layoutProseLineWith pm [] False

-- | Shape and lay out one buffer line using 'TextShape.shapeRun' with optional
-- fallback fonts and live-preview syntax delimiter hiding (@hideSyntax@).
layoutProseLineWith
  :: ProseMetrics
  -> [(Int, Font)]  -- ^ Optional system fallback faces (from 'tfsFallbacks').
  -> Bool           -- ^ @hideSyntax@: collapse Markdown delimiters to zero advance.
  -> Bool           -- ^ @isMd@: enable Markdown parsing.
  -> Bool           -- ^ @inFence@: inside fenced code block.
  -> Text           -- ^ Raw buffer line.
  -> ProseLayout
layoutProseLineWith pm fbs0 !hideSyntax !isMd !inFence !line =
  let !fbs    = take maxProseFallbacks fbs0
      !ft     = if null fbs then proseFaceTable else proseFaceTableWith fbs
      !kind   = proseLineKind isMd inFence line
      !lh     = proseLineHeight pm kind
      !basePp = kindPpem pm kind
      !codePp = if kind `elem` [PlH1, PlH2, PlH3, PlH4]
                  then max 9 (round (fromIntegral basePp * (0.86 :: Double)))
                  else pmCodePpem pm
      !quoteIndent = if kind == PlBlockquote then max 12 (pmBasePpem pm) else 0
      !x0     = fromIntegral (pmGutterW pm + pmPadX pm + quoteIndent)
      !spans  = parseProseSpans isMd kind line

      step (!curX, accG, accP, openPill) sp
        | hideSyntax && psSyntax sp =
            -- Hidden live-preview delimiter: zero visual advance, keep pill
            -- state consistent so pills still wrap the visible code body.
            (curX, accG, accP, openPill)
        | otherwise =
            let !useMono = psMono sp
                !pp      = if useMono then codePp else basePp
                !rp      = proseRunProps useMono pp (psBold sp) (psItalic sp)
                !txt     = psText sp
                !runs    = shapeRun ft rp txt
                !pillStart = case (psCodePill sp, openPill) of
                  (True, Nothing)  -> Just curX
                  (True, Just sx)  -> Just sx
                  (False, _)       -> Nothing
                !closedPills = case (psCodePill sp, openPill) of
                  (False, Just sx) -> if curX > sx then CodePillRect sx curX : accP else accP
                  _                -> accP
                (!endX, !gsRev) = foldl' (emitRun sp pp) (curX, accG) runs
            in (endX, gsRev, closedPills, pillStart)

      emitRun sp !pp (!cx0, acc0) gr =
        let !fid      = grFace gr
            !fk       = faceIdToCacheKey fbs fid
            !runMono  = psMono sp || isEmbeddedMonoFace fid
            !synthBld = psBold sp && not (isRealBoldFace fid)
            !synthItl = psItalic sp && not (isRealItalicFace fid)
        in foldl'
             (\(!cx, acc) sg ->
                 let !advPx = max 0 (fromIntegral (sgAdv sg) / (1280.0 :: Double))
                     !col   = psStart sp + grStart gr + sgChar sg
                     !g     = ShapedProseGlyph
                                { spgX         = cx
                                , spgAdv       = advPx
                                , spgCol       = col
                                , spgChars     = max 1 (sgChars sg)
                                , spgGid       = sgGid sg
                                , spgFaceKey   = fk
                                , spgMono      = runMono
                                , spgPpem      = pp
                                , spgBold      = synthBld
                                , spgItalic    = synthItl
                                , spgDim       = psDim sp
                                , spgAccent    = psAccent sp
                                , spgUnderline = psUnderline sp
                                , spgStrike    = psStrike sp
                                , spgCodePill  = psCodePill sp
                                }
                 in (cx + advPx, g : acc))
             (cx0, acc0)
             (grGlyphs gr)

      (!endX, !gsRev, !pills0, !mOpen) = foldl' step (x0, [], [], Nothing) spans
      !pills = reverse $ case mOpen of
        Just sx | endX > sx -> CodePillRect sx endX : pills0
        _                   -> pills0
  in ProseLayout
       { plKind    = kind
       , plHeight  = lh
       , plPpem    = basePp
       , plOriginX = x0
       , plGlyphs  = reverse gsRev
       , plPills   = pills
       , plEndX    = endX
       , plLineLen = T.length line
       }

-- | Represent an unwrapped 'ProseLayout' as a single 'ProseVisualRow'.
singleProseVisualRow :: ProseLayout -> ProseVisualRow
singleProseVisualRow pl = ProseVisualRow
  { pvrIndex    = 0
  , pvrColStart = 0
  , pvrColEnd   = plLineLen pl
  , pvrOriginX  = plOriginX pl
  , pvrEndX     = plEndX pl
  , pvrGlyphs   = plGlyphs pl
  , pvrPills    = plPills pl
  }

-- | Soft-wrap a shaped 'ProseLayout' on proportional word boundaries to fit
-- within @pmStripW - plOriginX - pmPadX@ pixels. Every character column
-- @0 .. plLineLen@ belongs to a unique 'ProseVisualRow'.
wrapProseLayout :: ProseMetrics -> ProseLayout -> Text -> [ProseVisualRow]
wrapProseLayout pm pl line =
  let !x0    = plOriginX pl
      !maxW  = max 24.0 (fromIntegral (pmStripW pm - pmPadX pm) - x0)
      !gsAll = plGlyphs pl
      !len   = plLineLen pl
  in if null gsAll || plEndX pl - x0 <= maxW
       then [singleProseVisualRow pl]
       else
         let isSpaceAt col =
               col >= 0 && col < len && let ch = T.index line col in ch == ' ' || ch == '\t'
             -- Split glyph stream into visual-row slices (each non-empty).
             splitRows [] = []
             splitRows gs@(g0 : _) =
               let !rStartX = spgX g0
                   -- Walk glyphs accumulating current row and remembering the
                   -- last break point immediately after a space/tab.
                   scan !accRev !_mBreak [] = (reverse accRev, [])
                   scan !accRev !mBreak rest@(g : gsRest) =
                     let !wNow = (spgX g + spgAdv g) - rStartX
                     in if not (null accRev) && wNow > maxW
                          then case mBreak of
                                 Just (bRev, bRest) -> (reverse bRev, bRest)
                                 Nothing            -> (reverse accRev, rest)
                          else
                            let !accRev' = g : accRev
                                !mBreak' = if isSpaceAt (spgCol g)
                                             then Just (accRev', gsRest)
                                             else mBreak
                            in scan accRev' mBreak' gsRest
                   (rowGs, remGs) = scan [] Nothing gs
               in rowGs : splitRows remGs
             chunks = splitRows gsAll
             buildRows !_ !_ [] = []
             buildRows !idx !colStart (rGs : rest) =
               let !firstX = case rGs of { (g : _) -> spgX g; [] -> x0 }
                   !dx     = x0 - firstX
                   !shifted = map (\g -> g { spgX = spgX g + dx }) rGs
                   !endX   = case reverse shifted of
                               (gl : _) -> spgX gl + spgAdv gl
                               []       -> x0
                   !colEnd = case rest of
                               ((gn : _) : _) -> spgCol gn
                               _              -> len
                   !pills  = pillsFromGlyphs shifted
                   !row    = ProseVisualRow
                               { pvrIndex    = idx
                               , pvrColStart = colStart
                               , pvrColEnd   = max colStart colEnd
                               , pvrOriginX  = x0
                               , pvrEndX     = endX
                               , pvrGlyphs   = shifted
                               , pvrPills    = pills
                               }
               in row : buildRows (idx + 1) colEnd rest
         in buildRows 0 0 chunks

pillsFromGlyphs :: [ShapedProseGlyph] -> [CodePillRect]
pillsFromGlyphs = reverse . finish . foldl' step ([], Nothing)
  where
    step (acc, mOpen) g
      | spgCodePill g =
          let !gEnd = spgX g + spgAdv g
          in case mOpen of
               Nothing      -> (acc, Just (spgX g, gEnd))
               Just (sx, _) -> (acc, Just (sx, gEnd))
      | otherwise = case mOpen of
          Just (sx, ex) | ex > sx -> (CodePillRect sx ex : acc, Nothing)
          _                       -> (acc, Nothing)
    finish (acc, Just (sx, ex)) | ex > sx = CodePillRect sx ex : acc
    finish (acc, _)                       = acc

-- | Find the visual row index containing character column @col@.
proseVisualRowForCol :: [ProseVisualRow] -> Int -> Int
proseVisualRowForCol [] _ = 0
proseVisualRowForCol rows !col = go rows
  where
    go [] = 0
    go [r] = pvrIndex r
    go (r : rs)
      | col < pvrColEnd r = pvrIndex r
      | otherwise         = go rs

-- | Exact pixel X coordinate of character column @col@ (@0 .. plLineLen@).
proseColToX :: ProseLayout -> Int -> Double
proseColToX pl = proseVisualColToX (singleProseVisualRow pl)

-- | Exact pixel X coordinate of character column @col@ inside a 'ProseVisualRow'.
proseVisualColToX :: ProseVisualRow -> Int -> Double
proseVisualColToX pvr !col
  | col <= pvrColStart pvr = pvrOriginX pvr
  | col >= pvrColEnd pvr   = pvrEndX pvr
  | otherwise              = go (pvrGlyphs pvr)
  where
    go [] = pvrEndX pvr
    go (g : gs)
      | col <= spgCol g = spgX g
      | col < spgCol g + spgChars g =
          let !frac = fromIntegral (col - spgCol g) / fromIntegral (max 1 (spgChars g))
          in spgX g + frac * spgAdv g
      | otherwise = go gs

-- | Map a horizontal pixel coordinate @xPx@ (in strip coordinates, where 0 is
-- the left edge of the text viewport including gutter) to the nearest
-- character column @0 .. plLineLen@.
proseXToCol :: ProseLayout -> Double -> Int
proseXToCol pl = proseVisualXToCol (singleProseVisualRow pl)

-- | Map a horizontal pixel coordinate @xPx@ to the nearest character column
-- within a 'ProseVisualRow'.
proseVisualXToCol :: ProseVisualRow -> Double -> Int
proseVisualXToCol pvr !xPx
  | xPx <= pvrOriginX pvr = pvrColStart pvr
  | xPx >= pvrEndX pvr    = pvrColEnd pvr
  | otherwise             = go (pvrGlyphs pvr)
  where
    go [] = pvrColEnd pvr
    go (g : gs)
      | xPx < spgX g + spgAdv g * 0.5 = spgCol g
      | xPx < spgX g + spgAdv g       = min (pvrColEnd pvr) (spgCol g + spgChars g)
      | otherwise                     = go gs

------------------------------------------------------------------------------
-- Bounded multi-ppem quarter-pixel glyph cache (reusing GlyphPhases)

-- | Maximum distinct @(faceKey, ppem, oblique)@ face-size slots retained at
-- once in 'ProseGlyphCache' (e.g. body, H1–H4, italic, inline code, fallback).
maxProseCacheSlots :: Int
maxProseCacheSlots = 16

-- | Maximum glyphs per '(faceKey, ppem, oblique)' slot.
maxProseCacheGlyphs :: Int
maxProseCacheGlyphs = 256

type ProseSlotKey = (Int, Int, Bool)  -- (faceKey, ppem, oblique)

data PhaseSlot = PhaseSlot
  { psMasks :: !(IM.IntMap GlyphPhases)
  , psStamp :: !Int
  }

-- | Bounded multi-size 4-phase quarter-pixel glyph mask cache for Prose View.
data ProseGlyphCache = ProseGlyphCache
  { pgcSlots :: !(M.Map ProseSlotKey PhaseSlot)
  , pgcTick  :: !Int
  }

emptyProseGlyphCache :: ProseGlyphCache
emptyProseGlyphCache = ProseGlyphCache M.empty 0

-- | Total number of cached glyph-phase entries across all active slots.
proseGlyphCacheSize :: ProseGlyphCache -> Int
proseGlyphCacheSize pgc =
  M.foldl' (\ !acc s -> acc + IM.size (psMasks s)) 0 (pgcSlots pgc)

-- Ensure every requested @(slotKey, gid)@ has its 4 quarter-pixel masks in
-- 'ProseGlyphCache', rasterising misses in a single 'ST' 'RasterCore.Env' per
-- slot and enforcing both 'maxProseCacheSlots' and 'maxProseCacheGlyphs'.
populateProseMissing
  :: [(Int, Font)]
  -> ProseGlyphCache
  -> M.Map ProseSlotKey IS.IntSet
  -> ProseGlyphCache
populateProseMissing fbs pgc0 reqMap = M.foldlWithKey' updateSlot pgc0 reqMap
  where
    updateSlot !pgc !sk !gids =
      let !t = pgcTick pgc + 1
          (existing, curMasks) = case M.lookup sk (pgcSlots pgc) of
            Just ps -> (True, psMasks ps)
            Nothing -> (False, IM.empty)
          !missing = IS.filter (\g -> g > 0 && not (IM.member g curMasks)) gids
      in if IS.null missing && existing
           then pgc { pgcSlots = M.insert sk (PhaseSlot curMasks t) (pgcSlots pgc)
                    , pgcTick  = t }
           else
             let (fk, ppem, obl) = sk
                 mFont = lookupProseFont fbs fk
             in case mFont of
                  Nothing -> pgc
                  Just f ->
                    let !baseMap = if IM.size curMasks + IS.size missing > maxProseCacheGlyphs
                                     then IM.empty
                                     else curMasks
                        !toRaster = IS.filter (\g -> g > 0 && not (IM.member g baseMap)) gids
                        !newMasks = if IS.null toRaster
                                      then baseMap
                                      else rasterPhaseBatch f ppem obl toRaster baseMap
                        !slots1 = M.insert sk (PhaseSlot newMasks t) (pgcSlots pgc)
                        !slots2 = evictOldSlots slots1
                    in ProseGlyphCache slots2 t

    evictOldSlots slots
      | M.size slots <= maxProseCacheSlots = slots
      | otherwise =
          let ordered = sortOn (psStamp . snd) (M.toList slots)
              dropN   = M.size slots - maxProseCacheSlots
          in foldl' (\m (k, _) -> M.delete k m) slots (take dropN ordered)

-- Rasterise a batch of glyphs into 4 quarter-pixel phases each (optionally
-- sheared by 12° for synthetic oblique) inside one shared ST RasterCore.Env.
rasterPhaseBatch
  :: Font -> Int -> Bool -> IS.IntSet -> IM.IntMap GlyphPhases -> IM.IntMap GlyphPhases
rasterPhaseBatch f !ppem !oblique !gids !acc0 = runST $ do
  let !upem  = fontUnitsPerEm f
      !s     = if upem > 0 then fromIntegral ppem / upem else 0
      !shear = if oblique then 0.21 * s else 0
      !mHinter = glyphHinter f s s
  env <- newEnv defaultBudget
  let go !m [] = pure m
      go !m (g : gs) = do
        let path = case mHinter of
              Just h  -> fromMaybe (glyphPath f g) (h g)
              Nothing -> glyphPath f g
        !p0 <- rasterGlyphMaskST env (Affine s 0 shear (-s) 0.00 0) path
        !p1 <- rasterGlyphMaskST env (Affine s 0 shear (-s) 0.25 0) path
        !p2 <- rasterGlyphMaskST env (Affine s 0 shear (-s) 0.50 0) path
        !p3 <- rasterGlyphMaskST env (Affine s 0 shear (-s) 0.75 0) path
        go (IM.insert g (GlyphPhases p0 p1 p2 p3) m) gs
  go acc0 (IS.toList gids)

------------------------------------------------------------------------------
-- Content-addressed strip keys & RGBA rasterisation

-- | Maximum pixel area for one rendered prose strip (8192 × 256).
maxProseStripPixels :: Int
maxProseStripPixels = 8192 * 256

-- | Content-addressed key for one rendered prose line (or wrapped visual row) strip.
data ProseStripKey = ProseStripKey
  { pskHash        :: !Word64
  , pskLineNum     :: !Int           -- ^ 1-based line number (0 when gutter hidden or wrap continuation).
  , pskIsCurLine   :: !Bool
  , pskIsMd        :: !Bool
  , pskInFence     :: !Bool
  , pskHideSyntax  :: !Bool          -- ^ True when live-preview syntax hiding applies.
  , pskScrollX     :: !Int           -- ^ Horizontal scroll offset in pixels (0 when wrapped).
  , pskWrapIdx     :: !Int           -- ^ -1 when unwrapped; >= 0 visual row index when wrapped.
  , pskIsLastRow   :: !Bool          -- ^ True when unwrapped or last wrapped visual row of the line.
  , pskFallbackIds :: ![Int]         -- ^ Stable keys of active system fallback faces.
  , pskText        :: !Text
  , pskMetrics     :: !ProseMetrics
  , pskPalette     :: !ProsePalette
  , pskSel         :: !(Maybe (Int, Int, Bool))
  , pskDiagnostics :: !(IM.IntMap (Maybe RGB8)) -- Colour changes at absolute character columns.
  , pskCursor      :: !(Maybe StripCursor)
  } deriving (Eq, Ord, Show)

fnvOffset, fnvPrime :: Word64
fnvOffset = 14695981039346656037
fnvPrime  = 1099511628211

fnvByte :: Word64 -> Word8 -> Word64
fnvByte !h !b = (h `xor` fromIntegral b) * fnvPrime
{-# INLINE fnvByte #-}

fnvInt :: Word64 -> Int -> Word64
fnvInt !h !n =
  let !u = fromIntegral n :: Word64
      !h1 = fnvByte h  (fromIntegral (u .&. 0xFF))
      !h2 = fnvByte h1 (fromIntegral ((u `shiftR` 8) .&. 0xFF))
      !h3 = fnvByte h2 (fromIntegral ((u `shiftR` 16) .&. 0xFF))
  in fnvByte h3 (fromIntegral ((u `shiftR` 24) .&. 0xFF))
{-# INLINE fnvInt #-}

fnvText :: Word64 -> Text -> Word64
fnvText !h0 = T.foldl' (\ !h c -> fnvInt h (ord c)) h0

-- | Convenience unwrapped 'ProseStripKey' builder (raw syntax visible, 0 scrollX,
-- no fallbacks).
buildProseStripKey
  :: ProseMetrics
  -> ProsePalette
  -> Int
  -> Bool
  -> Bool
  -> Bool
  -> Text
  -> Maybe (Int, Int, Bool)
  -> Maybe StripCursor
  -> Maybe ProseStripKey
buildProseStripKey pm pal lineNum isCurLine isMd inFence txt mSel mCur =
  buildProseStripKeyWith pm pal lineNum isCurLine isMd inFence False 0 (-1) True [] txt mSel mCur

-- | Build a 'ProseStripKey' for buffer line (or wrapped visual row) @lineNum@
-- with live-preview syntax hiding, horizontal scroll, wrap row index, and
-- fallback font IDs. Returns 'Nothing' if neither embedded font is loaded or
-- the strip exceeds 'maxProseStripPixels'.
buildProseStripKeyWith
  :: ProseMetrics
  -> ProsePalette
  -> Int
  -> Bool
  -> Bool
  -> Bool
  -> Bool           -- ^ @hideSyntax@
  -> Int            -- ^ @scrollX@ (px; 0 when wrapped)
  -> Int            -- ^ @wrapIdx@ (-1 unwrapped, >= 0 wrapped row index)
  -> Bool           -- ^ @isLastRow@
  -> [Int]          -- ^ Fallback face keys
  -> Text
  -> Maybe (Int, Int, Bool)
  -> Maybe StripCursor
  -> Maybe ProseStripKey
buildProseStripKeyWith pm pal !lineNum !isCurLine !isMd !inFence !hideSyntax !scrollX0 !wrapIdx !isLastRow fbIds0 !txt !mSel !mCur
  | isNothing fineFont && isNothing monoFont = Nothing
  | not (fitsPixelCap maxProseStripPixels (pmStripW pm) lh) = Nothing
  | otherwise =
      let !scrollX = if wrapIdx >= 0 then 0 else max 0 scrollX0
          !fbIds   = take maxProseFallbacks fbIds0
          !flags   = (if isCurLine then 1 else 0)
                   + (if isMd then 2 else 0)
                   + (if inFence then 4 else 0)
                   + (if hideSyntax then 8 else 0)
                   + (if isLastRow then 16 else 0)
          !h0 = fnvInt (fnvInt (fnvInt (fnvInt fnvOffset lineNum) flags) scrollX) wrapIdx
          !h1 = foldl' fnvInt h0 fbIds
          !h2 = fnvText h1 txt
          !h3 = fnvInt (fnvInt (fnvInt h2 (pmBasePpem pm)) (pmBaseH pm)) (pmStripW pm)
          !h4 = case mSel of
            Nothing -> fnvInt h3 (-1)
            Just (s, e, eol) -> fnvInt (fnvInt (fnvInt h3 s) e) (if eol then 1 else 0)
          !h5 = case mCur of
            Nothing -> fnvInt h4 (-2)
            Just (StripCursor c (r, g, b) bar) ->
              fnvInt (fnvInt (fnvInt (fnvInt (fnvInt h4 c) (fromIntegral r))
                (fromIntegral g)) (fromIntegral b)) (if bar then 1 else 0)
      in Just ProseStripKey
           { pskHash        = h5
           , pskLineNum     = lineNum
           , pskIsCurLine   = isCurLine
           , pskIsMd        = isMd
           , pskInFence     = inFence
           , pskHideSyntax  = hideSyntax
           , pskScrollX     = scrollX
           , pskWrapIdx     = wrapIdx
           , pskIsLastRow   = isLastRow
           , pskFallbackIds = fbIds
           , pskText        = txt
           , pskMetrics     = pm
           , pskPalette     = pal
           , pskSel         = mSel
           , pskDiagnostics = IM.empty
           , pskCursor      = mCur
           }
  where
    !kind = proseLineKind isMd inFence txt
    !lh   = proseLineHeight pm kind

-- | Render a 'ProseStripKey' using embedded Fine + Mono only.
renderProseStrip
  :: ProseGlyphCache
  -> ProseStripKey
  -> (ProseGlyphCache, BS.ByteString)
renderProseStrip = renderProseStripWith []

-- | Render a 'ProseStripKey' into an opaque @pmStripW × lineH@ RGBA
-- 'ByteString', using optional fallback faces and updating 'ProseGlyphCache'
-- for any unseen glyphs.
renderProseStripWith
  :: [(Int, Font)]
  -> ProseGlyphCache
  -> ProseStripKey
  -> (ProseGlyphCache, BS.ByteString)
renderProseStripWith fbs0 pgc0 key =
  let !fbs  = take maxProseFallbacks fbs0
      !pm   = pskMetrics key
      !pal  = pskPalette key
      !pl   = layoutProseLineWith pm fbs (pskHideSyntax key) (pskIsMd key) (pskInFence key) (pskText key)
      !pvr  = if pskWrapIdx key >= 0
                then let vrows = wrapProseLayout pm pl (pskText key)
                     in case drop (pskWrapIdx key) vrows of
                          (r : _) -> r
                          []      -> case reverse vrows of
                                       (rl : _) -> rl
                                       []       -> singleProseVisualRow pl
                else singleProseVisualRow pl
      !shiftX = if pskWrapIdx key >= 0 then 0.0 else fromIntegral (max 0 (pskScrollX key)) :: Double
      !kind = plKind pl
      !w    = pmStripW pm
      !h    = plHeight pl
      !gutW = pmGutterW pm
      !stroke = pmStrokePx pm
      !baseF  = fromMaybe (fromMaybe (error "ProseStrip: no font") monoFont) fineFont
      !baseY  = round (rowBaseline baseF (plPpem pl) 0 (fromIntegral h)) :: Int
      !gutPpem = max 9 (pmCodePpem pm - 1)
      !showGutNum = gutW > 0 && pskLineNum key > 0 && pskWrapIdx key <= 0
      !gutStr  = if showGutNum then show (pskLineNum key) else ""
      !gutRun  = if null gutStr
                   then []
                   else let rp = proseRunProps True gutPpem False False
                        in shapeRun proseFaceTable rp (T.pack gutStr)
      -- Gather all missing glyph IDs grouped by (faceKey, ppem, oblique),
      -- skipping off-screen glyphs when horizontally scrolled.
      !visGlyphs =
        [ g
        | g <- pvrGlyphs pvr
        , let !gx = spgX g - shiftX
        , gx + spgAdv g + 4 >= fromIntegral gutW && gx - 4 <= fromIntegral w
        ]
      !req0 = foldl'
                (\m g ->
                    if spgGid g > 0
                      then let !sk = (spgFaceKey g, spgPpem g, spgItalic g)
                           in M.insertWith IS.union sk (IS.singleton (spgGid g)) m
                      else m)
                M.empty
                visGlyphs
      !req1 = foldl'
                (\m gr -> foldl'
                    (\m' sg ->
                        if sgGid sg > 0
                          then M.insertWith IS.union (monoCacheKey, gutPpem, False) (IS.singleton (sgGid sg)) m'
                          else m')
                    m (grGlyphs gr))
                req0
                gutRun
      !pgc1 = populateProseMissing fbs pgc0 req1
      !slots = pgcSlots pgc1
      !bgCol = case kind of
        PlCodeBlock  -> ppCodeBg pal
        PlFenceDelim -> ppCodeBg pal
        _            -> ppBg pal
      !rgba = BI.unsafeCreate (w * h * 4) $ \dst -> do
        -- 1. Background fill (+ subtle code-block side tint).
        fillRGBA dst w h (Just bgCol)
        when (gutW > 0 && bgCol /= ppBg pal) $
          fillRectRGBA dst w h 0 0 gutW h (ppBg pal)
        -- 2. Blockquote accent bar (continuous across wrapped visual rows).
        when (kind == PlBlockquote) $ do
          let !bx = gutW + pmPadX pm - round shiftX
              !by0 = if pskWrapIdx key > 0 then 0 else 2
              !by1 = if pskWrapIdx key >= 0 && not (pskIsLastRow key) then h else max 1 (h - 2)
              !bw  = max 2 (stroke + 1)
              !cl0 = max gutW bx
              !cl1 = min w (bx + bw)
          when (cl1 > cl0 && by1 > by0) $
            fillRectRGBA dst w h cl0 by0 (cl1 - cl0) (by1 - by0) (ppQuoteBar pal)
        -- 3. H1 subtle bottom divider (only on the last visual row of H1).
        when (kind == PlH1 && pskIsLastRow key) $
          fillRectRGBA dst w h (gutW + pmPadX pm) (h - 1) (max 0 (w - gutW - 2 * pmPadX pm)) 1 (ppRuleCol pal)
        -- 4. Horizontal rule line across the prose column.
        when (kind == PlRule && pskWrapIdx key <= 0) $ do
          let !rx0 = gutW + pmPadX pm
              !rw  = max 0 (w - rx0 - pmPadX pm)
          fillRectRGBA dst w h rx0 (h `div` 2) rw (max 1 stroke) (ppRuleCol pal)
        -- 5. Inline code rounded pills (shifted by horizontal scroll, clipped to text area).
        forM_ (pvrPills pvr) $ \(CodePillRect x0 x1) -> do
          let !sx0 = floor (x0 - shiftX - 2)
              !sx1 = ceiling (x1 - shiftX + 2)
              !px0 = max gutW sx0
              !px1 = min w sx1
              !pw  = px1 - px0
              !py0 = max 1 ((h * 14) `div` 100)
              !ph  = max 4 ((h * 72) `div` 100)
          when (pw >= 2) $
            drawRoundedRectRGBA dst w h px0 py0 pw ph 4 (ppCodeBg pal) 255
        -- 6. Pixel-exact selection highlight.
        case pskSel key of
          Just (s0, e0, eol) -> do
            let !sx0 = floor (proseVisualColToX pvr s0 - shiftX) :: Int
                !sx1 = if eol
                         then w
                         else ceiling (proseVisualColToX pvr e0 - shiftX) :: Int
                !cl0 = max gutW (min w sx0)
                !cl1 = max cl0 (min w sx1)
            when (cl1 > cl0) $
              fillRectRGBA dst w h cl0 0 (cl1 - cl0) h (ppSelBg pal)
          Nothing -> pure ()
        -- 7. Gutter line number (right-aligned inside gutter on first visual row).
        when (not (null gutRun) && gutW > 4) $ do
          let !gutWpx = sum [ fromIntegral (grWidth gr) / (1280.0 :: Double) | gr <- gutRun ]
              !gx0    = max 2 (fromIntegral gutW - gutWpx - fromIntegral (max 4 (pmPadX pm)))
              !gCol   = if pskIsCurLine key then ppGutterCur pal else ppGutterFg pal
              !gMap   = maybe IM.empty psMasks (M.lookup (monoCacheKey, gutPpem, False) slots)
          blitGutterRun dst w h 0 gutW gMap gCol baseY gx0 gutRun
        -- 8. Shaped proportional / monospace / fallback glyphs with 4-phase quarter-pixel precision.
        let !clipL = gutW
            !clipR = w
        forM_ visGlyphs $ \g -> do
          let !fg = glyphColor pal kind g
              !gx = spgX g - shiftX
          when (spgGid g > 0) $ do
            let !sk = (spgFaceKey g, spgPpem g, spgItalic g)
            case M.lookup sk slots >>= IM.lookup (spgGid g) . psMasks of
              Just phases -> do
                let (!qx, !ph) = snapQuarterPx gx
                    !mask = pickPhase phases ph
                blitGlyphMaskClipped dst w h clipL 0 clipR h mask qx baseY fg
                when (spgBold g) $
                  blitGlyphMaskClipped dst w h clipL 0 clipR h mask (qx + 1) baseY fg
              Nothing -> pure ()
          when (spgUnderline g) $ do
            let !ux0 = max clipL (floor gx)
                !ux1 = min clipR (ceiling (gx + spgAdv g))
                !uy  = min (h - stroke) (baseY + max 2 (spgPpem g `div` 8))
            when (ux1 > ux0) $
              fillRectRGBA dst w h ux0 uy (ux1 - ux0) stroke fg
          when (spgStrike g) $ do
            let !sx0 = max clipL (floor gx)
                !sx1 = min clipR (ceiling (gx + spgAdv g))
                !sy  = max 0 (baseY - (spgPpem g * 3) `div` 10)
            when (sx1 > sx0) $
              fillRectRGBA dst w h sx0 sy (sx1 - sx0) stroke fg
        -- 9. Use the same shaped advances as hit testing, including partial
        -- ligatures. One pitch keeps the wave continuous across narrow/wide
        -- glyphs. Only visible glyphs participate, even on a long line.
        let marks = pskDiagnostics key
            pitch = max 6 (plPpem pl * 3 `div` 5)
            uy = min (h - 3) (baseY + max 2 (plPpem pl `div` 7))
        when (not (IM.null marks)) $ forM_ visGlyphs $ \g -> do
          let start = spgCol g
              end = start + spgChars g
              edge c = round (spgX g - shiftX + spgAdv g * fromIntegral (c-start)
                              / fromIntegral (spgChars g))
              paint c = when (c < end) $ do
                let next = maybe end (min end . fst) (IM.lookupGT c marks)
                    x0 = max clipL (edge c)
                    x1 = min clipR (edge next)
                case IM.lookupLE c marks of
                  Just (_,Just rgb) | x1 > x0 -> drawUndercurl dst w h x0 (x1-x0) pitch uy stroke rgb
                  _ -> pure ()
                paint next
          paint start
        -- 10. Pixel-exact cursor at proseVisualColToX - shiftX.
        case pskCursor key of
          Just (StripCursor cCol curRgb isBar) -> do
            let !cx0 = round (proseVisualColToX pvr cCol - shiftX) :: Int
            when (cx0 >= gutW && cx0 < w) $
              if isBar
                then let !bw = max 2 (stroke + 1)
                     in fillRectRGBA dst w h cx0 1 (min bw (w - cx0)) (max 1 (h - 2)) curRgb
                else let !cx1 = round (proseVisualColToX pvr (cCol + 1) - shiftX) :: Int
                         !bw  = max 6 (cx1 - cx0)
                     in fillRectRGBA dst w h cx0 0 (min bw (w - cx0)) h curRgb
          Nothing -> pure ()
  in (pgc1, rgba)

glyphColor :: ProsePalette -> ProseLineKind -> ShapedProseGlyph -> RGB8
glyphColor pal kind g
  | spgDim g    = ppDim pal
  | spgMono g   = ppCodeFg pal
  | spgAccent g = if kind `elem` [PlH1, PlH2, PlH3, PlH4] then ppHeading pal else ppAccent pal
  | kind == PlBlockquote = ppQuoteFg pal
  | otherwise   = ppFg pal

blitGutterRun
  :: Ptr Word8 -> Int -> Int -> Int -> Int -> IM.IntMap GlyphPhases
  -> RGB8 -> Int -> Double -> [GlyphRun] -> IO ()
blitGutterRun dst !w !h !clipL !clipR !gMap !col !baseY = goRuns
  where
    goRuns !_ [] = pure ()
    goRuns !x (gr : grs) = do
      x' <- goGlyphs x (grGlyphs gr)
      goRuns x' grs
    goGlyphs !x [] = pure x
    goGlyphs !x (sg : sgs) = do
      case IM.lookup (sgGid sg) gMap of
        Just phases -> do
          let (!qx, !ph) = snapQuarterPx x
              !mask = pickPhase phases ph
          blitGlyphMaskClipped dst w h clipL 0 clipR h mask qx baseY col
        Nothing -> pure ()
      let !adv = fromIntegral (sgAdv sg) / (1280.0 :: Double)
      goGlyphs (x + adv) sgs
