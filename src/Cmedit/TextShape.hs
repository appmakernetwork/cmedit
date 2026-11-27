{-# OPTIONS_GHC -fno-omit-yields #-}
{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE OverloadedStrings #-}
-- | Text shaping for the graphical page view (plan 0043, workstream B):
-- which face draws each character, how wide it is, and where a line may
-- break.
--
-- __The types and signatures in this module are a frozen contract__ (see
-- @docs\/plans\/incomplete\/0043-contracts.md@). Workstream B owns the
-- /bodies/: everything marked @PLACEHOLDER (WS B)@ is a simple, total,
-- honest stand-in that the layout workstream can build against today, and B
-- replaces it without changing a signature. A signature change goes
-- through the coordinator.
--
-- __This is the single quantisation boundary.__ Font advances and kerning
-- pairs are 'Double's in the font readers; they become 'Twip64' here and
-- nowhere else, /per glyph advance/ ('quantEm': @round (ems * emSize)@) and
-- per kerning adjustment. Everything downstream (line breaking,
-- justification, pagination checkpoints) is integer arithmetic on these
-- values, which is what makes two layouts of one page equal bit for bit. A
-- consumer must never re-measure text from a 'Font' itself.
--
-- __Faces.__ The driver builds one 'FaceTable' per open document
-- (workstream G): it asks 'docFaceNeeds' which (family, bold, italic)
-- combinations the document's /text/ actually uses and for what kinds of
-- character, loads each through "Cmedit.FontProvider" (@fontFor@ with
-- 'faceRequests', @fontForClass@ for fallbacks) or from the document's
-- embedded fonts, and records for every 'FaceKey' a /chain/ of faces: the
-- face itself or its substitute first, then fallbacks for the kinds of
-- character it lacks. Shaping walks the chain per character. The table is
-- immutable for the life of a pagination, so a layout is a pure function of
-- (table, model, checkpoint).
--
-- __Font metrics.__ 'faceMetrics' reads "Cmedit.FontCore"'s vertical and
-- decoration metrics (@fontLineGap@, the @fontWin*@ and @fontTypo*@ pairs,
-- @fontUseTypoMetrics@, @fontUnderline*@, @fontStrike*@), and 'shapeRun'
-- applies @fontGposKerning@, falling back to the legacy @fontKerning@,
-- under the 'kernApplies' gate. Nothing else in the page view reads them.
--
-- Pure, total and bounded: no function here throws on any input, and the
-- work is linear in the text.
module Cmedit.TextShape
  ( -- * Faces
    FaceId(..)
  , noFace
  , DocFace(..)
  , SymbolFont(..)
  , FaceKey(..)
  , mkFaceKey
  , faceKeyRequest
  , faceRequests
  , runFaceKey
  , FaceTable(..)
  , emptyFaceTable
  , faceChain
  , lookupFace
  , maxDocFaces
  , maxDocFaceBytes
  , maxDocFaceKeys
    -- * What a document needs
  , CharNeeds(..)
  , needLatin, needCJK, needSymbol, needMath, needOther
  , hasNeed
  , charNeeds
  , docFaceNeeds
    -- * Quantisation
  , emSize
  , quantEm
  , maxAdvance
  , kernApplies
    -- * Font selection
  , charSlot
  , slotFamily
  , FaceItem(..)
  , itemise
    -- * Shaping and measuring
  , ShapedGlyph(..)
  , GlyphRun(..)
  , LineMetrics(..)
  , shapeRun
  , measureRun
  , runMetrics
  , faceMetrics
  , zeroWidthChar
    -- * Line breaking
  , BreakOpp(..)
  , Breaks
  , breakBefore
  , breaksLength
  , BreakRules(..)
  , defaultBreakRules
  , breakRulesFor
  , lineBreaks
  , objectChar
  , inlineLetter
  ) where

import Data.Array.Unboxed (UArray, bounds, listArray, (!))
import Data.Bits ((.&.), (.|.))
import Data.Char (isSpace, ord)
import Data.Foldable (foldl')
import qualified Data.IntMap.Strict as IM
import Data.List (sortOn)
import qualified Data.Map.Strict as M
import Data.Maybe (isJust, mapMaybe)
import qualified Data.Set as S
import Data.Text (Text)
import qualified Data.Text as T
import Data.Word (Word8)

import Cmedit.DocModel
import Cmedit.Font
  ( Font, fontAscent, fontDescent, fontLineGap, fontMatrix, fontStrikePos, fontStrikeThick
  , fontTypoAscent, fontTypoDescent, fontTypoLineGap, fontUnderlinePos, fontUnderlineThick
  , fontUseTypoMetrics, fontWinAscent, fontWinDescent
  , glyphAdvance, glyphForChar, glyphGposKerning, glyphKerning )
import Cmedit.FontSys (FontRequest(..), SymbolFont(..), fontRequest)
import Cmedit.Geom (Affine(..))

------------------------------------------------------------------------------
-- Faces

-- | A face's identity within one document's 'FaceTable', and what the
-- painter packs into glyph cache keys (@Cmedit.DocPaint.faceGlyphKey@).
--
-- It is __one way of drawing with one font program__, not the program: the
-- driver allocates a distinct id (from
-- @Cmedit.FontProvider.allocFaceKeys@, so it can never collide with a
-- system face's own key or with another document's) for every combination
-- of (font program, synthetic bold, synthetic italic, symbol font) the
-- document uses. One loaded Arial serving both regular text and a
-- synthesised bold is therefore two 'DocFace's with two ids sharing one
-- 'dfFont', and their emboldened and plain outlines get different glyph
-- cache keys.
newtype FaceId = FaceId Int
  deriving (Eq, Ord, Show)

-- | \"No face\": the chain had nothing loaded (no fonts installed, or
-- discovery has not finished). Text is still measured (half an em per
-- character) so pagination can proceed; it is drawn as nothing.
noFace :: FaceId
noFace = FaceId (-1)

-- | One face of a document's table. Not 'Eq' (a 'Font' is a record of
-- closures); compare 'dfId's.
data DocFace = DocFace
  { dfId         :: !FaceId
  , dfFont       :: Font
  , dfProgram    :: !Int
      -- ^ The font program's own identity (its "Cmedit.FontProvider" key):
      -- equal for the 'DocFace's that share one 'dfFont'. The per-document
      -- caps count distinct programs, not faces.
  , dfSubstitute :: !Bool
      -- ^ Not the family the document asked for.
  , dfSynthBold  :: !Bool
      -- ^ Bold was asked for and the program is not bold: the painter
      -- emboldens the outlines. Advances are /not/ widened (Word does not).
  , dfSynthItalic :: !Bool
      -- ^ Likewise italic: the painter shears the outlines.
  , dfSymbols    :: !(Maybe SymbolFont)
      -- ^ The symbol font the /requested/ family is (@FontSys.symbolFontOf@),
      -- when this face is a substitute for it: shaping then maps the run's
      -- private-use codes through @FontSys.puaCandidates@ before looking
      -- for a glyph. 'Nothing' for the real symbol font, which draws its
      -- own codes.
  , dfBytes      :: !Int
      -- ^ Size of the font program, for the per-document cap.
  } deriving (Show)

-- | What a run asks for, as the 'FaceTable' is keyed: a family name
-- (stripped and lower-cased by 'mkFaceKey', so "Arial" and "arial " are one
-- key) and the two style bits.
data FaceKey = FaceKey
  { fkFamily :: !Text
  , fkBold   :: !Bool
  , fkItalic :: !Bool
  } deriving (Eq, Ord, Show)

-- | The canonical key for a family as written. The text is rebuilt, so the
-- key never retains the document's buffer.
mkFaceKey :: Text -> Bool -> Bool -> FaceKey
mkFaceKey fam = FaceKey (T.toLower (T.strip fam))

-- | The plain "Cmedit.FontProvider" request for a key.
faceKeyRequest :: FaceKey -> FontRequest
faceKeyRequest k = (fontRequest (fkFamily k)) { frBold = fkBold k, frItalic = fkItalic k }

-- | The requests to try for a key, in order, using what the document's
-- font table says about the family ('dmFonts'): the family itself, then
-- its alternate names, each carrying the table's hints (a fixed pitch asks
-- for a monospaced substitute, a roman family for a serif one, a symbol
-- charset for a symbolic one). Just 'faceKeyRequest' for a family the
-- table does not list. The driver's half is
-- @firstJust (fontFor provider files) (faceRequests model key)@.
faceRequests :: DocModel -> FaceKey -> [FontRequest]
faceRequests dm k = case filter ((== fkFamily k) . T.toLower . T.strip . fiName) (dmFonts dm) of
  (fi : _) -> map (hint fi) (fkFamily k : take 8 (fiAltNames fi))
  [] -> [faceKeyRequest k]
  where
    hint fi fam = (fontRequest (T.strip fam))
      { frBold = fkBold k, frItalic = fkItalic k
      , frMono = fiPitch fi == FpFixed || fiGeneric fi == FgModern
      , frSerif = fiGeneric fi == FgRoman
      , frSymbolic = fiSymbol fi }

-- | The key a run uses for the characters of one font slot.
runFaceKey :: RunProps -> FontSlot -> FaceKey
runFaceKey rp slot = mkFaceKey (slotFamily (rpFonts rp) slot) (rpBold rp) (rpItalic rp)

-- | Every face a document's layout may use.
--
-- The driver guarantees: every id in 'ftChains' and 'ftLastResort' is a key
-- of 'ftFaces'; chains are in preference order; the faces hold at most
-- 'maxDocFaces' distinct font /programs/ ('dfProgram') and
-- 'maxDocFaceBytes' of font program between them (past the cap, further
-- keys share the last-resort chain and 'ftNotes' says so). A key the table
-- has no chain for uses 'ftLastResort', so lookup is total.
data FaceTable = FaceTable
  { ftFaces      :: !(IM.IntMap DocFace)
      -- ^ By the 'Int' inside the 'FaceId'.
  , ftChains     :: !(M.Map FaceKey [FaceId])
      -- ^ For each requested key: its face (or substitute) first, then the
      -- fallbacks to try for characters it has no glyph for (a CJK face, a
      -- symbol face, a math face: whatever 'docFaceNeeds' said the key's
      -- text needs).
  , ftLastResort :: ![FaceId]
      -- ^ The document's default face and generic fallbacks, tried after a
      -- key's own chain and for keys with none.
  , ftVersion    :: !Int
      -- ^ Bumped by the driver whenever the set of faces changes (font
      -- discovery finishing). Part of a pagination's identity: checkpoints
      -- made under one version are not valid under another (plan §5.1).
  , ftNotes      :: ![String]   -- ^ "Calibri not installed; using Carlito", "font cap reached", …
  } deriving (Show)

-- | No faces at all: everything measures at half an em and draws nothing.
emptyFaceTable :: FaceTable
emptyFaceTable = FaceTable IM.empty M.empty [] 0 []

-- | The faces to try for a key, in order: its own chain, then the last
-- resort, without repeats.
faceChain :: FaceTable -> FaceKey -> [DocFace]
faceChain ft k =
  let own = M.findWithDefault [] k (ftChains ft)
      ids = own ++ filter (`notElem` own) (ftLastResort ft)
  in mapMaybe (lookupFace ft) ids

lookupFace :: FaceTable -> FaceId -> Maybe DocFace
lookupFace ft (FaceId i) = IM.lookup i (ftFaces ft)

-- | Font programs one document may pin (they sit outside
-- "Cmedit.FontProvider"'s own LRU for as long as the document's layout
-- environment lives), and their total size. CJK faces are about 20 MiB
-- each.
maxDocFaces, maxDocFaceBytes :: Int
maxDocFaces = 24
maxDocFaceBytes = 128 * 1024 * 1024

-- | Distinct keys 'docFaceNeeds' reports. A document that names more
-- families than this gets the last-resort chain for the rest.
maxDocFaceKeys :: Int
maxDocFaceKeys = 256

------------------------------------------------------------------------------
-- What a document needs

-- | The kinds of character a key's text contains: a small bit set, so the
-- driver loads a fallback only where one is needed (a CJK face only for
-- keys that actually set CJK text).
newtype CharNeeds = CharNeeds Int
  deriving (Eq, Ord, Show)

instance Semigroup CharNeeds where
  CharNeeds a <> CharNeeds b = CharNeeds (a .|. b)

instance Monoid CharNeeds where
  mempty = CharNeeds 0

needLatin, needCJK, needSymbol, needMath, needOther :: CharNeeds
-- | Latin, Greek, Cyrillic, digits and common punctuation; also set for a
-- key that only supplies line metrics (a paragraph mark, a tab).
needLatin = CharNeeds 1
-- | Han, kana, hangul, CJK punctuation and full-width forms.
needCJK = CharNeeds 2
-- | Private-use codes U+F000–U+F0FF: a symbol font's characters.
needSymbol = CharNeeds 4
-- | Mathematical operators, arrows and alphanumerics, and any text of an
-- equation.
needMath = CharNeeds 8
-- | Anything else (other scripts, dingbats, emoji).
needOther = CharNeeds 16

-- | Does a set include all of another?
hasNeed :: CharNeeds -> CharNeeds -> Bool
hasNeed (CharNeeds a) (CharNeeds b) = a .&. b == b

-- | The kind of one character.
charNeeds :: Char -> CharNeeds
charNeeds c
  | o < 0x0530 = needLatin
  | o >= 0xf000 && o <= 0xf0ff = needSymbol
  | (o >= 0x2190 && o <= 0x23ff) || (o >= 0x27c0 && o <= 0x27ef) || (o >= 0x2900 && o <= 0x2bff)
      || (o >= 0x1d400 && o <= 0x1d7ff) = needMath
  | o >= 0x1e00 && o <= 0x218f = needLatin
  | charSlot HintDefault c == SlotEastAsia = needCJK
  | otherwise = needOther
  where o = ord c

-- | Every (family, bold, italic) combination the document's text uses,
-- with the kinds of character it sets in it, in order of first use (so
-- under the face cap the body's own fonts are loaded before a font named
-- once in a footnote). At most 'maxDocFaceKeys'.
--
-- A key is reported only for a slot that some character of the run
-- actually falls in ('charSlot'): a Western document whose every style
-- names @eastAsia="SimSun"@ asks for no CJK face at all. Properties that
-- set no characters (a paragraph mark, a tab, a break) report their
-- 'SlotAscii' key with 'needLatin', since they still give a line its
-- height. An equation's text adds 'needMath' to its key.
docFaceNeeds :: DocModel -> [(FaceKey, CharNeeds)]
docFaceNeeds dm =
  [ (k, needs) | (k, (_, needs)) <- sortOn (fst . snd) (M.toList (foldDoc visit M.empty dm)) ]
  where
    visit = Visit { vRun = addRun mempty, vObj = addObj }

    -- An equation's characters also need a math face, whatever they are.
    addObj m o = case o of
      ObjMath _ -> foldObject (Visit { vRun = addRun needMath, vObj = \a _ -> a }) m o
      _ -> m

    addRun extra !m rp txt
      | T.null txt = add (runFaceKey rp SlotAscii) (needLatin <> extra) m
      | otherwise =
          let hint = rfHint (rpFonts rp)
              step !acc c = M.insertWith (<>) (charSlot hint c) (charNeeds c <> extra) acc
              perSlot = T.foldl' step M.empty txt
          in M.foldlWithKey' (\ !acc slot needs -> add (runFaceKey rp slot) needs acc) m perSlot

    add k needs !m = case M.lookup k m of
      Just (i, old) -> let !new = old <> needs in M.insert k (i, new) m
      Nothing
        | M.size m >= maxDocFaceKeys -> m
        | otherwise -> let !i = M.size m in M.insert k (i, needs) m

------------------------------------------------------------------------------
-- Quantisation

-- | A run's em size in layout units: 640 per half-point.
emSize :: RunProps -> Twip64
emSize rp = halfPtsT (max 2 (min 3276 (rpSizeHp rp)))

-- | A measurement in ems at an em size, rounded to the nearest unit: the
-- one place a font's 'Double' becomes a layout integer. NaN and infinities
-- are 0; the result is clamped.
quantEm :: Double -> Twip64 -> Twip64
quantEm ems em
  | isNaN ems || isInfinite ems = 0
  | abs ems > 1.0e6 = 0
  | otherwise = clampTwip64 (round (ems * fromIntegral em))

-- | The largest advance one glyph may have (2^31 units, about 23 000
-- inches). Every 'sgAdv' is clamped to @0..maxAdvance@, so the width of a
-- run of at most 'maxRunChars' characters fits in 43 bits and the widths of
-- every run of a document sum without overflow.
maxAdvance :: Twip64
maxAdvance = 2147483648

-- | Word's kerning gate: pair kerning applies to a run only when it has a
-- @w:kern@ threshold and its size reaches it.
kernApplies :: RunProps -> Bool
kernApplies rp = rpKernHp rp > 0 && rpSizeHp rp >= rpKernHp rp

------------------------------------------------------------------------------
-- Font selection

-- | Which of a run's four fonts a character takes (ECMA-376 §17.3.2.26).
--
-- PLACEHOLDER (WS B): the coarse reading. ASCII is 'SlotAscii'; the
-- Arabic, Hebrew, Syriac and Thaana blocks are 'SlotCs'; CJK, kana, hangul
-- and full-width forms are 'SlotEastAsia'; everything else is 'SlotHAnsi'
-- unless the hint says East Asian and the character is in one of the
-- ambiguous ranges (here: U+2000–U+2FFF). B implements the specification's
-- range table exactly.
charSlot :: FontHint -> Char -> FontSlot
charSlot hint c
  | o < 0x80 = SlotAscii
  | o >= 0x0590 && o <= 0x07bf = SlotCs
  | o >= 0xfb1d && o <= 0xfdff = SlotCs
  | o >= 0xfe70 && o <= 0xfeff = SlotCs
  | isEastAsian = SlotEastAsia
  | hint == HintEastAsia && o >= 0x2000 && o < 0x3000 = SlotEastAsia
  | otherwise = SlotHAnsi
  where
    o = ord c
    isEastAsian = (o >= 0x1100 && o <= 0x11ff) || (o >= 0x2e80 && o <= 0xa4cf)
               || (o >= 0xac00 && o <= 0xd7af) || (o >= 0xf900 && o <= 0xfaff)
               || (o >= 0xfe30 && o <= 0xfe4f) || (o >= 0xff00 && o <= 0xffef)
               || (o >= 0x20000 && o <= 0x3ffff)

-- | The family a slot names.
slotFamily :: RunFonts -> FontSlot -> Text
slotFamily rf slot = case slot of
  SlotAscii -> rfAscii rf
  SlotHAnsi -> rfHAnsi rf
  SlotEastAsia -> rfEastAsia rf
  SlotCs -> rfCs rf

-- | A maximal stretch of a run's text drawn by one face.
data FaceItem = FaceItem
  { itFace  :: !FaceId   -- ^ 'noFace' when no face in the chain has the characters (and none is loaded to draw a missing-glyph box).
  , itStart :: !Int      -- ^ Character offset in the run's text.
  , itLen   :: !Int      -- ^ Characters, at least 1.
  } deriving (Eq, Show)

-- | Split a run's text by the face that draws each character: the slot
-- ('charSlot'), then the first face of that slot's chain ('faceChain')
-- with a glyph for it, else the chain's first face (which draws its
-- missing-glyph box). Items are in order, adjacent and cover the text
-- exactly; the text's characters are taken as written (case mapping for
-- 'rpCaps' happens in 'shapeRun', which calls this).
--
-- __A character's face depends on that character alone__, never on what
-- comes before it in the text, with one exception that cannot straddle a
-- line break: a combining mark or variation selector takes the face of the
-- base it follows. That is what lets the tail of a run be re-shaped from a
-- line start and come out the same ('shapeRun').
--
-- PLACEHOLDER (WS B): no mark attachment, and no Symbol or Wingdings
-- private-use mapping ('dfSymbols', through @FontSys.puaCandidates@).
itemise :: FaceTable -> RunProps -> Text -> [FaceItem]
itemise ft rp txt = merge (zipWith one [0 ..] (T.unpack txt))
  where
    hint = rfHint (rpFonts rp)
    chains = M.fromList [ (s, faceChain ft (runFaceKey rp s)) | s <- [SlotAscii, SlotHAnsi, SlotEastAsia, SlotCs] ]
    one :: Int -> Char -> FaceItem
    one i c =
      let chain = M.findWithDefault [] (charSlot hint c) chains
          fid = case filter (\f -> isJust (glyphForChar (dfFont f) c)) chain of
                  (f : _) -> dfId f
                  [] -> case chain of
                          (f : _) -> dfId f
                          [] -> noFace
      in FaceItem fid i 1
    merge (a : b : rest)
      | itFace a == itFace b = merge (FaceItem (itFace a) (itStart a) (itLen a + itLen b) : rest)
      | otherwise = a : merge (b : rest)
    merge xs = xs

------------------------------------------------------------------------------
-- Shaping and measuring

-- | One glyph of a shaped run.
data ShapedGlyph = ShapedGlyph
  { sgGid   :: !Int
      -- ^ Glyph id in the run's face (0, the missing-glyph box, when the
      -- face lacks the character).
  , sgAdv   :: !Twip64
      -- ^ Advance to the next glyph's origin: the quantised font advance,
      -- plus the quantised kerning against the next glyph of the same
      -- 'GlyphRun', plus the run's letter spacing, scaled by 'rpScale'.
      -- Always within @0..'maxAdvance'@.
  , sgChar  :: !Int
      -- ^ Character offset, in the text 'shapeRun' was given, of the first
      -- character of the cluster this glyph belongs to. Non-decreasing
      -- along a run.
  , sgChars :: !Int
      -- ^ Characters in that cluster, on the cluster's first glyph; 0 on
      -- its other glyphs. Summed over a run they cover its character range
      -- exactly, which is what lets selection map a glyph back to text and
      -- a line break land between clusters.
  } deriving (Eq, Show)

-- | Vertical metrics of a face at a size, all in layout units.
data LineMetrics = LineMetrics
  { lmAscent  :: !Twip64   -- ^ Above the baseline, positive.
  , lmDescent :: !Twip64   -- ^ Below the baseline, positive.
  , lmLineGap :: !Twip64
      -- ^ External leading. @lmAscent + lmDescent + lmLineGap@ is the
      -- face's natural (\"single\") line height.
  , lmUlPos   :: !Twip64   -- ^ Underline centre, distance /below/ the baseline (positive down).
  , lmUlThick :: !Twip64   -- ^ At least one unit.
  , lmStPos   :: !Twip64   -- ^ Strikeout centre, distance /above/ the baseline.
  , lmStThick :: !Twip64
  } deriving (Eq, Show)

-- | A stretch of shaped glyphs in one face at one size.
data GlyphRun = GlyphRun
  { grFace    :: !FaceId        -- ^ 'noFace': measured, not drawn.
  , grEm      :: !Twip64
      -- ^ The em size the glyphs are drawn at. Smaller than the run's
      -- 'emSize' for superscripts, subscripts and the lower-case letters of
      -- small capitals.
  , grHScale  :: !Int           -- ^ Horizontal stretch of the outlines in percent ('rpScale'); already in the advances.
  , grRise    :: !Twip64        -- ^ Baseline shift, positive /up/ (super\/subscript plus 'rpPosition').
  , grStart   :: !Int           -- ^ Character range of the input text this run covers.
  , grLen     :: !Int
  , grGlyphs  :: ![ShapedGlyph]
  , grWidth   :: !Twip64        -- ^ The sum of the glyphs' 'sgAdv'.
  , grMetrics :: !LineMetrics
      -- ^ Of the face at the /run's/ size ('emSize'), not at 'grEm': a
      -- superscript does not shrink its line (the layout adds 'grRise'
      -- itself where it matters).
  } deriving (Eq, Show)

-- | A character that takes no room and draws nothing wherever it stands in
-- a line: the zero-width space, non-joiner and joiner (U+200B–U+200D), the
-- word joiner (U+2060), the byte-order mark (U+FEFF) and the soft hyphen
-- (U+00AD). The layout draws a hyphen itself when it breaks a line at a
-- soft hyphen; shaping never does.
zeroWidthChar :: Char -> Bool
zeroWidthChar c = c == '\x00ad' || (c >= '\x200b' && c <= '\x200d') || c == '\x2060' || c == '\xfeff'

-- | Shape a run's text: itemise it, pick glyphs, quantise advances, apply
-- kerning under 'kernApplies', letter spacing, horizontal scaling, case
-- mapping ('rpCaps') and super\/subscript sizing.
--
-- The contract every implementation keeps:
--
-- * The result's runs are in text order, adjacent, and cover the input's
--   characters exactly ('grStart', 'grLen'); an empty text gives @[]@.
-- * Shaping is /context-free at the run boundary/: no kerning or ligature
--   crosses from one call's text into another's, so a paragraph may be
--   shaped inline by inline.
-- * __A tail re-shapes to the tail.__ For any offset @k@ that is a cluster
--   boundary, shaping @T.drop k text@ yields the glyphs and advances of the
--   whole text's shaping from @k@ on. Nothing about a glyph may depend on
--   the characters before its cluster (no look-behind in itemisation, case
--   mapping or advance), and the kerning of a pair is carried by its
--   /left/ glyph, so dropping the left glyph drops the pair's kerning with
--   it. The layout relies on this to resume a paragraph at a line start
--   without re-shaping what is already on earlier pages.
-- * 'sgAdv' is within @0..'maxAdvance'@, so widths are monotone in the
--   text and cannot overflow.
-- * A 'zeroWidthChar' has an advance of 0 (no letter spacing either) and
--   is drawn as nothing, whichever face it lands in.
-- * No ligature merges characters that a line break could separate unless
--   the glyph's 'sgChars' says so (the default is none, as Word).
--
-- PLACEHOLDER (WS B): one glyph per character at the font's own advance
-- (half an em with no face) with pair kerning under the gate; no case
-- mapping, no super\/subscript sizing, no letter spacing, no scaling.
shapeRun :: FaceTable -> RunProps -> Text -> [GlyphRun]
shapeRun ft rp txt = map one (itemise ft rp txt)
  where
    em = emSize rp
    kern = kernApplies rp
    chars = T.unpack txt
    one it =
      let mface = lookupFace ft (itFace it)
          cs = take (itLen it) (drop (itStart it) chars)
          gidOf c = case mface of
            Just f -> maybe 0 id (glyphForChar (dfFont f) c)
            Nothing -> 0
          gids = map gidOf cs
          nexts = map Just (drop 1 (zip cs gids)) ++ [Nothing]
          glyph i (c, g) next
            | zeroWidthChar c = ShapedGlyph g 0 i 1
            | otherwise = case mface of
                Nothing -> ShapedGlyph 0 (quantEm 0.5 em) i 1
                Just f ->
                  let fnt = dfFont f
                      k = case next of
                        Just (c', g') | kern && not (zeroWidthChar c') -> quantEm (kernEm fnt g g') em
                        _ -> 0
                      adv = quantEm (advanceEm fnt g) em + k
                  in ShapedGlyph g (max 0 (min maxAdvance adv)) i 1
          gs = zipWith3 glyph [itStart it ..] (zip cs gids) nexts
      in GlyphRun
           { grFace = itFace it, grEm = em, grHScale = 100, grRise = 0
           , grStart = itStart it, grLen = itLen it
           , grGlyphs = gs, grWidth = sum (map sgAdv gs)
           , grMetrics = maybe (fallbackMetrics em) (`faceMetrics` em) mface }

-- A glyph's advance in ems.
advanceEm :: Font -> Int -> Double
advanceEm f g = let Affine a _ _ _ _ _ = fontMatrix f in glyphAdvance f g * a

-- A pair's kerning in ems: GPOS when the font has it, else the legacy table.
kernEm :: Font -> Int -> Int -> Double
kernEm f g g' =
  let Affine a _ _ _ _ _ = fontMatrix f
      gpos = glyphGposKerning f g g'
  in (if gpos /= 0 then gpos else glyphKerning f g g') * a

-- | The width of a run's text: the sum of 'grWidth' over 'shapeRun'. (B may
-- give it a faster path; it must stay equal to that sum.)
measureRun :: FaceTable -> RunProps -> Text -> Twip64
measureRun ft rp txt = sum (map grWidth (shapeRun ft rp txt))

-- | The metrics a run contributes to a line when it has no text of its own
-- (an empty paragraph's mark, a tab, a break): those of the first face of
-- its 'SlotAscii' chain at the run's size.
runMetrics :: FaceTable -> RunProps -> LineMetrics
runMetrics ft rp = case faceChain ft (runFaceKey rp SlotAscii) of
  (f : _) -> faceMetrics f (emSize rp)
  [] -> fallbackMetrics (emSize rp)

-- | A face's vertical metrics at an em size, by the rule Word and
-- LibreOffice share: the @OS\/2@ typographic ascent, descent and line gap
-- when the font sets @USE_TYPO_METRICS@; otherwise the @hhea@ ascent,
-- descent and line gap, but never less than the @OS\/2@ win ascent and
-- descent (which then absorb the gap). Underline and strikeout come from
-- the font's own tables.
--
-- PLACEHOLDER (WS B): the rule as stated; B checks it against the oracle's
-- baseline-pitch measurements and adjusts.
faceMetrics :: DocFace -> Twip64 -> LineMetrics
faceMetrics f em
  | fontUseTypoMetrics fnt =
      mk (fontTypoAscent fnt) (negate (fontTypoDescent fnt)) (fontTypoLineGap fnt)
  | otherwise =
      let a0 = fontAscent fnt; d0 = negate (fontDescent fnt); g0 = max 0 (fontLineGap fnt)
          a = max a0 (fontWinAscent fnt); d = max d0 (negate (fontWinDescent fnt))
          g = max 0 (g0 - ((a - a0) + (d - d0)))
      in mk a d g
  where
    fnt = dfFont f
    q x = max 0 (quantEm x em)
    mk a d g = LineMetrics
      { lmAscent = q a, lmDescent = q d, lmLineGap = q g
      , lmUlPos = q (negate (fontUnderlinePos fnt)), lmUlThick = max 1 (q (fontUnderlineThick fnt))
      , lmStPos = q (fontStrikePos fnt), lmStThick = max 1 (q (fontStrikeThick fnt)) }

-- With no face: 0.8 em above, 0.2 below, the conventional rule positions.
fallbackMetrics :: Twip64 -> LineMetrics
fallbackMetrics em = LineMetrics
  { lmAscent = quantEm 0.8 em, lmDescent = quantEm 0.2 em, lmLineGap = 0
  , lmUlPos = quantEm 0.1 em, lmUlThick = max 1 (quantEm 0.05 em)
  , lmStPos = quantEm 0.3 em, lmStThick = max 1 (quantEm 0.05 em) }

------------------------------------------------------------------------------
-- Line breaking

-- | Whether a line may end before a character.
data BreakOpp
  = NoBreak
  | BreakAllowed
  | BreakMandatory   -- ^ The line must end here (after a paragraph or line separator in the text).
  deriving (Eq, Ord, Show)

-- | The break opportunities of a text: one class per character offset
-- @0..n@, \"may a line end /before/ the character at this offset\". The
-- end, offset @n@, is always 'BreakMandatory'; offset 0 is 'NoBreak' unless
-- it is also the end (the empty text has the one offset, and it is the
-- end).
newtype Breaks = Breaks (UArray Int Word8)
  deriving (Eq, Show)

-- | The class at an offset; 'NoBreak' outside @0..n@.
breakBefore :: Breaks -> Int -> BreakOpp
breakBefore (Breaks a) i
  | i < lo || i > hi = NoBreak
  | otherwise = case a ! i of
      0 -> NoBreak
      1 -> BreakAllowed
      _ -> BreakMandatory
  where (lo, hi) = bounds a

-- | The length @n@ of the text the breaks were computed for.
breaksLength :: Breaks -> Int
breaksLength (Breaks a) = snd (bounds a)

-- | The kinsoku sets: characters that may not begin a line and characters
-- that may not end one.
data BreakRules = BreakRules
  { brNoStart :: !(S.Set Char)
  , brNoEnd   :: !(S.Set Char)
  } deriving (Eq, Show)

-- | Closing punctuation, small kana and the prolonged sound mark may not
-- start a line; opening brackets may not end one.
defaultBreakRules :: BreakRules
defaultBreakRules = BreakRules
  { brNoStart = S.fromList ("!%),.:;?]}\x00a2\x00b0\x2019\x201d\x2030\x2032\x2033\x2103\x3001\x3002\x3005\x3009\x300b\x300d\x300f\x3011\x3015\x3041\x3043\x3045\x3047\x3049\x3063\x3083\x3085\x3087\x308e\x309b\x309c\x309d\x309e\x30a1\x30a3\x30a5\x30a7\x30a9\x30c3\x30e3\x30e5\x30e7\x30ee\x30f5\x30f6\x30fb\x30fc\x30fd\x30fe\xff01\xff05\xff09\xff0c\xff0e\xff1a\xff1b\xff1f\xff3d\xff5d" :: String)
  , brNoEnd = S.fromList ("$([{\x00a3\x00a5\x2018\x201c\x3008\x300a\x300c\x300e\x3010\x3014\xff04\xff08\xff3b\xff5b\xffe1\xffe5" :: String) }

-- | The rules a document asks for: its custom kinsoku sets when it has
-- them (@w:noLineBreaksBefore@\/@After@), the built-in ones otherwise, and
-- none when it switches kinsoku off.
breakRulesFor :: DocSettings -> BreakRules
breakRulesFor st
  | setNoteNoKinsoku st = BreakRules S.empty S.empty
  | otherwise = BreakRules
      { brNoStart = pick (setNoBreakBefore st) (brNoStart defaultBreakRules)
      , brNoEnd = pick (setNoBreakAfter st) (brNoEnd defaultBreakRules) }
  where pick t dflt = if T.null t then dflt else S.fromList (T.unpack t)

-- | The character the layout puts in a paragraph's break text where an
-- inline /object/ stands ('IObject': a picture, a drawing, a chart, an
-- equation): U+FFFC, with a break allowed on either side of it.
objectChar :: Char
objectChar = '\xfffc'

-- | The character the layout puts in a paragraph's break text where an
-- atomic inline that reads as part of a word stands: a footnote or endnote
-- reference, a note's own mark, a field. A plain letter, so the usual
-- rules apply and a reference mark never wraps away from the word it
-- follows, nor a page number from the bracket around it.
inlineLetter :: Char
inlineLetter = 'x'

-- | The break opportunities of a paragraph's text (UAX #14 subset plus CJK
-- character-level breaks under the kinsoku rules).
--
-- __The layout calls this on a paragraph's text, not per run__: a word can
-- span runs. It builds that text from the inlines in order: an 'IRun''s
-- characters as written; a tab as U+0009; an 'IBreak' as U+2028; an
-- 'IObject' as one 'objectChar'; a field, a note reference or a note mark
-- as one 'inlineLetter'; an 'IAnchor' as nothing. Offsets into it
-- therefore map back to (inline, character).
--
-- __It may be called on the text from a line start on.__ When a paragraph
-- is resumed on a later page the layout passes only the text from the
-- resume point, so a long paragraph is not re-analysed in full on every
-- page it crosses. For that to be sound, the classes of offsets 1 and up
-- of a suffix that starts at a line start (a position where the whole
-- text's class was 'BreakAllowed' or 'BreakMandatory') must equal the
-- whole text's classes at the same characters: an implementation's rules
-- may look back no further than the previous break opportunity.
--
-- Guarantees: the end is 'BreakMandatory' and offset 0 otherwise
-- 'NoBreak'; a break is never reported inside a grapheme cluster (before a
-- combining mark); after U+2028, U+2029 or a newline the class is
-- 'BreakMandatory'; never after U+00A0, U+2011 or U+2060, nor before them.
--
-- PLACEHOLDER (WS B): breaks after a run of spaces, after a hyphen or a
-- soft hyphen, on either side of an 'objectChar' and between East Asian
-- characters (honouring the rules); B implements the UAX #14 pair table
-- subset.
lineBreaks :: BreakRules -> Text -> Breaks
lineBreaks rules txt = Breaks (listArray (0, n) classes)
  where
    cs = T.unpack txt
    n = length cs
    classes :: [Word8]
    classes | n == 0 = [2]
            | otherwise = 0 : go cs
    -- 'go' yields the class before each character after the first, then the
    -- class at the end.
    go (a : rest@(b : _)) = pair a b : go rest
    go _ = [2]
    pair a b
      | a == '\x2028' || a == '\x2029' || a == '\n' = 2
      | glue a || glue b = 0
      | isMark b = 0
      | isSpace b = 0
      | isSpace a = 1
      | a == objectChar || b == objectChar = 1
      | (a == '-' || a == '\x00ad' || a == '\x2010') && not (isSpace b) = 1
      | wide a || wide b =
          if S.member b (brNoStart rules) || S.member a (brNoEnd rules) then 0 else 1
      | otherwise = 0
    glue c = c == '\x00a0' || c == '\x2011' || c == '\x2060' || c == '\x202f' || c == '\xfeff'
    isMark c = let o = ord c in (o >= 0x0300 && o <= 0x036f) || (o >= 0x1ab0 && o <= 0x1aff)
                             || (o >= 0x20d0 && o <= 0x20ff) || (o >= 0xfe00 && o <= 0xfe0f)
                             || o == 0x200d || (o >= 0x3099 && o <= 0x309a)
    wide c = charSlot HintDefault c == SlotEastAsia
