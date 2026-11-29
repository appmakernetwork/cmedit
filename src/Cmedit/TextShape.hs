{-# OPTIONS_GHC -fno-omit-yields #-}
{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE OverloadedStrings #-}
-- | Text shaping for the graphical page view (plan 0043, workstream B):
-- which face draws each character, how wide it is, and where a line may
-- break.
--
-- __The types and signatures in this module are a frozen contract__ (see
-- @docs\/plans\/incomplete\/0043-contracts.md@). Workstream B owns the
-- /bodies/: every exported type and signature is frozen; a signature change
-- goes through the coordinator.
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
  , missingGlyphEm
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

import Data.Array.ST (STUArray, newArray, runSTUArray, writeArray)
import Data.Array.Unboxed (UArray, bounds, (!))
import Data.Bits ((.&.), (.|.))
import Data.Char (GeneralCategory(..), chr, generalCategory, isLower, ord)
import Data.Foldable (foldl')
import qualified Data.IntMap.Strict as IM
import Data.List (sortOn)
import qualified Data.Map.Strict as M
import Data.Maybe (listToMaybe, mapMaybe)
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
import Cmedit.FontSys (FontRequest(..), SymbolFont(..), fontRequest, puaCandidates)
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

-- Clamp a run spacing or baseline shift to Word's ±1584 pt range.
clampSpacing :: Twip64 -> Twip64
clampSpacing x = max (negate maxRunSpacing) (min maxRunSpacing x)

------------------------------------------------------------------------------
-- Font selection

-- | Which of a run's four fonts a character takes (ECMA-376 §17.3.2.26 and
-- @[MS-OI29500]@ §2.1.88).
--
-- * Basic Latin (@0000–007F@) takes 'SlotAscii'.
-- * Complex scripts (Hebrew, Arabic, Syriac, Thaana, NKo, Samaritan, Mandaic,
--   Indic, Thai, Lao, Tibetan, Myanmar, Khmer, and Hebrew\/Arabic presentation
--   forms @FB1D–FDFF@, @FE70–FEFE@) take 'SlotCs'.
-- * Unconditionally East Asian blocks (Hangul Jamo & Syllables, CJK Radicals,
--   Kangxi Radicals, IDC, CJK Symbols & Punctuation, Hiragana, Katakana,
--   Bopomofo, Kanbun, Enclosed\/Compatibility CJK, CJK Unified Ideographs
--   BMP & Extensions A–H, Yi, Vertical\/Compatibility\/Small\/Halfwidth &
--   Fullwidth forms) take 'SlotEastAsia'.
-- * Ambiguous blocks (selected Latin-1 symbols, Spacing Modifier Letters,
--   Combining Diacritical Marks, Greek, Cyrillic, General Punctuation through
--   Dingbats @2000–27BF@, Private Use Area @E000–F8FF@, and Latin\/Armenian
--   presentation forms @FB00–FB1C@) follow @w:hint@: 'SlotEastAsia' under
--   'HintEastAsia', 'SlotCs' under 'HintCs', and 'SlotHAnsi' under
--   'HintDefault'.
-- * Everything else takes 'SlotHAnsi'.
charSlot :: FontHint -> Char -> FontSlot
charSlot hint c
  | o < 0x0080 = SlotAscii
  | isCs = SlotCs
  | isEastAsian = SlotEastAsia
  | isAmbiguous = case hint of
      HintEastAsia -> SlotEastAsia
      HintCs       -> SlotCs
      HintDefault  -> SlotHAnsi
  | otherwise = SlotHAnsi
  where
    o = ord c
    -- Complex-script blocks (Hebrew, Arabic, Syriac, Thaana, NKo, Indic, SE Asian, presentation forms).
    isCs = (o >= 0x0590 && o <= 0x0fff)
        || (o >= 0x1000 && o <= 0x109f)
        || (o >= 0x1780 && o <= 0x17ff)
        || (o >= 0xfb1d && o <= 0xfdff)
        || (o >= 0xfe70 && o <= 0xfefe)
    -- Unconditionally East Asian blocks (ECMA-376 §17.3.2.26 / [MS-OI29500] §2.1.88).
    isEastAsian = (o >= 0x1100 && o <= 0x11ff)     -- Hangul Jamo
               || (o >= 0x2e80 && o <= 0x2fdf)     -- CJK Radicals Supplement, Kangxi Radicals
               || (o >= 0x2ff0 && o <= 0x33ff)     -- IDC, CJK Symbols, Kana, Bopomofo, Hangul Compat, Kanbun, Enclosed/Compat CJK
               || (o >= 0x3400 && o <= 0x4dbf)     -- CJK Unified Ideographs Extension A
               || (o >= 0x4e00 && o <= 0x9fff)     -- CJK Unified Ideographs
               || (o >= 0xa000 && o <= 0xa4cf)     -- Yi Syllables & Radicals
               || (o >= 0xa960 && o <= 0xa97f)     -- Hangul Jamo Extended-A
               || (o >= 0xac00 && o <= 0xd7ff)     -- Hangul Syllables & Hangul Jamo Extended-B
               || (o >= 0xf900 && o <= 0xfaff)     -- CJK Compatibility Ideographs
               || (o >= 0xfe10 && o <= 0xfe1f)     -- Vertical Forms
               || (o >= 0xfe30 && o <= 0xfe6f)     -- CJK Compatibility Forms & Small Form Variants
               || (o >= 0xff00 && o <= 0xffef)     -- Halfwidth and Fullwidth Forms
               || (o >= 0x20000 && o <= 0x3ffff)   -- CJK Extensions B–H & Compatibility Supplement
    -- Hint-sensitive (ambiguous) ranges from [MS-OI29500] §2.1.88.
    isAmbiguous = isAmbiguousLatin1
               || (o >= 0x02b0 && o <= 0x04ff)     -- Spacing Modifiers, Combining Diacritics, Greek, Cyrillic
               || (o >= 0x2000 && o <= 0x27bf)     -- General Punctuation through Dingbats
               || (o >= 0xe000 && o <= 0xf8ff)     -- Private Use Area (SlotHAnsi under HintDefault, so Symbol/Wingdings PUA uses hAnsi)
               || (o >= 0xfb00 && o <= 0xfb1c)     -- Latin/Armenian Alphabetic Presentation Forms
    -- Latin-1 Supplement symbols that switch to East Asian under hint="eastAsia":
    -- A1, A4, A7-A8, AA, AD, AF, B0-B4, B6-BA, BC-BF, D7, F7.
    isAmbiguousLatin1 = o >= 0x00a1 && o <= 0x00f7 &&
      ( o == 0x00a1 || o == 0x00a4 || o == 0x00a7 || o == 0x00a8
     || o == 0x00aa || o == 0x00ad || o == 0x00af
     || (o >= 0x00b0 && o <= 0x00b4)
     || (o >= 0x00b6 && o <= 0x00ba)
     || (o >= 0x00bc && o <= 0x00bf)
     || o == 0x00d7 || o == 0x00f7 )

-- | The family a slot names.
slotFamily :: RunFonts -> FontSlot -> Text
slotFamily rf slot = case slot of
  SlotAscii -> rfAscii rf
  SlotHAnsi -> rfHAnsi rf
  SlotEastAsia -> rfEastAsia rf
  SlotCs -> rfCs rf

-- Pre-resolved fallback chain for one font slot.
data SlotChain = SlotChain
  { scFaces :: ![DocFace]
  , scHead  :: !(Maybe DocFace)
  , scSym   :: !(Maybe SymbolFont)
  }

data SlotChains = SlotChains
  { chAscii    :: !SlotChain
  , chHAnsi    :: !SlotChain
  , chEastAsia :: !SlotChain
  , chCs       :: !SlotChain
  }

buildSlotChains :: FaceTable -> RunProps -> SlotChains
buildSlotChains ft rp = SlotChains
  { chAscii    = mk SlotAscii
  , chHAnsi    = mk SlotHAnsi
  , chEastAsia = mk SlotEastAsia
  , chCs       = mk SlotCs }
  where
    mk s = let fs = faceChain ft (runFaceKey rp s)
           in SlotChain fs (listToMaybe fs) (listToMaybe (mapMaybe dfSymbols fs))

chainForSlot :: SlotChains -> FontSlot -> SlotChain
chainForSlot sc slot = case slot of
  SlotAscii    -> chAscii sc
  SlotHAnsi    -> chHAnsi sc
  SlotEastAsia -> chEastAsia sc
  SlotCs       -> chCs sc

-- Combining marks and variation selectors (Unicode Mn, Mc, Me): attach to the
-- preceding base character's face and grapheme cluster.
isClusterExtend :: Char -> Bool
isClusterExtend c = case generalCategory c of
  NonSpacingMark       -> True
  SpacingCombiningMark -> True
  EnclosingMark        -> True
  _                    -> False

-- Non-spacing and enclosing marks: take zero letter spacing and zero fallback
-- advance when no face is loaded.
isNonSpacingMark :: Char -> Bool
isNonSpacingMark c = case generalCategory c of
  NonSpacingMark -> True
  EnclosingMark  -> True
  _              -> False

-- Find the first face in a list that has a glyph for a character.
findGlyphIn :: [DocFace] -> Char -> Maybe (DocFace, Int)
findGlyphIn [] _ = Nothing
findGlyphIn (f : fs) c = case glyphForChar (dfFont f) c of
  Just g  -> Just (f, g)
  Nothing -> findGlyphIn fs c

-- Try candidate Unicode characters in preference order, each across the whole
-- fallback chain (best candidate first, per FontSys.puaCandidates).
findCandidateIn :: [DocFace] -> [Char] -> Maybe (DocFace, Int)
findCandidateIn _ [] = Nothing
findCandidateIn fs (u : us) = case findGlyphIn fs u of
  Just r  -> Just r
  Nothing -> findCandidateIn fs us

-- Resolve one character against a slot's fallback chain, returning the chosen
-- face (if any) and glyph id.
--
-- Symbol / Wingdings PUA handling:
--   * For PUA codes (U+F020–U+F0FF): try the chosen primary face directly first
--     (a real Symbol/Wingdings font draws its own PUA codes). Only when that
--     face lacks the PUA glyph and a substitute 'SymbolFont' is active do we
--     map through 'puaCandidates', trying each candidate in order across the
--     fallback chain.
--   * For legacy single-byte codes (0x20–0xFF) when the chain is a substitute
--     for a 'SymbolFont' ('dfSymbols' = 'Just'): map through 'puaCandidates'
--     across the fallback chain so e.g. 'a' in Symbol draws Greek alpha rather
--     than Latin 'a' from a Unicode fallback font.
resolveInChain :: SlotChain -> Char -> (Maybe DocFace, Int)
resolveInChain sc c
  | zeroWidthChar c = (scHead sc, -1)
  | o >= 0xf020 && o <= 0xf0ff =
      case scHead sc >>= \f0 -> fmap (\g -> (f0, g)) (glyphForChar (dfFont f0) c) of
        Just (f0, g) -> (Just f0, g)
        Nothing -> case scSym sc of
          Just sf -> case findCandidateIn (scFaces sc) (puaCandidates sf c) of
            Just (f, g) -> (Just f, g)
            Nothing -> fallbackDirect (drop 1 (scFaces sc))
          Nothing -> fallbackDirect (drop 1 (scFaces sc))
  | o >= 0x0020 && o <= 0x00ff, Just sf <- scSym sc =
      case findCandidateIn (scFaces sc) (puaCandidates sf c) of
        Just (f, g) -> (Just f, g)
        Nothing     -> fallbackDirect (scFaces sc)
  | otherwise = fallbackDirect (scFaces sc)
  where
    o = ord c
    fallbackDirect fs = case findGlyphIn fs c of
      Just (f, g) -> (Just f, g)
      Nothing     -> (scHead sc, 0)

-- Resolve a character, attaching combining marks / variation selectors to the
-- preceding base's face when that face carries the mark (or when no fallback
-- carries it either).
resolveCharWithPrev :: FontHint -> SlotChains -> Maybe DocFace -> Char -> (Maybe DocFace, Int)
resolveCharWithPrev hint chains mPrev c
  | isClusterExtend c, Just pf <- mPrev =
      case glyphForChar (dfFont pf) c of
        Just g  -> (Just pf, g)
        Nothing ->
          let sc = chainForSlot chains (charSlot hint c)
          in case findGlyphIn (scFaces sc) c of
               Just (f, g) -> (Just f, g)
               Nothing     -> (Just pf, 0)
  | otherwise = resolveInChain (chainForSlot chains (charSlot hint c)) c

faceIdOf :: Maybe DocFace -> FaceId
faceIdOf = maybe noFace dfId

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
itemise :: FaceTable -> RunProps -> Text -> [FaceItem]
itemise ft rp txt
  | T.null txt = []
  | otherwise  = go 0 Nothing Nothing [] txt
  where
    hint = rfHint (rpFonts rp)
    chains = buildSlotChains ft rp
    go !i mPrev mCur acc t = case T.uncons t of
      Nothing -> reverse (maybe acc (: acc) mCur)
      Just (c, rest) ->
        let isZw = zeroWidthChar c
            (mFace, _) = resolveCharWithPrev hint chains (if isClusterExtend c then mPrev else Nothing) c
            !fid = faceIdOf mFace
            mPrev' = if isZw then Nothing else mFace
        in case mCur of
             Nothing ->
               go (i + 1) mPrev' (Just (FaceItem fid i 1)) acc rest
             Just (FaceItem cf cs cl)
               | cf == fid ->
                   go (i + 1) mPrev' (Just (FaceItem cf cs (cl + 1))) acc rest
               | otherwise ->
                   go (i + 1) mPrev' (Just (FaceItem fid i 1)) (FaceItem cf cs cl : acc) rest

------------------------------------------------------------------------------
-- Shaping and measuring

-- | One glyph of a shaped run.
data ShapedGlyph = ShapedGlyph
  { sgGid   :: !Int
      -- ^ Glyph id in the run's face (0, the missing-glyph box, when the
      -- face lacks the character; -1 for 'zeroWidthChar', whose outline is
      -- empty in "Cmedit.Font").
  , sgAdv   :: !Twip64
      -- ^ Advance to the next glyph's origin: the quantised font advance,
      -- plus the quantised kerning against the next glyph of the same
      -- 'GlyphRun', scaled by 'rpScale', plus the run's letter spacing.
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

-- Context-free single-character uppercase mapping (fast path for ASCII, full
-- Unicode mapping via Data.Text for non-ASCII so e.g. 'ß' -> "SS").
upperChars :: Char -> [Char]
upperChars c
  | c >= 'a' && c <= 'z' = [chr (ord c - 32)]
  | ord c < 0x80         = [c]
  | otherwise            = T.unpack (T.toUpper (T.singleton c))

-- Internal per-character resolution record before grouping into GlyphRuns.
data CharStep = CharStep
  { csIdx       :: !Int
  , csGids      :: ![Int]
  , csIsZw      :: !Bool
  , csIsNoSpace :: !Bool
  , csIsMark    :: !Bool
  }

-- Intermediate glyph carrying cluster info before advance/kerning computation.
data PreGlyph = PreGlyph
  { pgGid       :: !Int
  , pgIsZw      :: !Bool
  , pgIsNoSpace :: !Bool
  , pgChar      :: !Int
  , pgChars     :: !Int
  }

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
shapeRun :: FaceTable -> RunProps -> Text -> [GlyphRun]
shapeRun ft rp txt
  | T.null txt = []
  | otherwise  = collect 0 Nothing False Nothing [] txt
  where
    hint    = rfHint (rpFonts rp)
    chains  = buildSlotChains ft rp
    runEm   = emSize rp
    -- Super/subscript sizing (58% matches LibreOffice DFLT_ESC_PROP and sits
    -- between Word's 50% and 65% measurements) and vertical baseline shift.
    (scriptEm, scriptRise) = case rpVertAlign rp of
      VertBaseline -> (runEm, 0)
      VertSuper    -> (max 1 (quantEm 0.58 runEm), quantEm 0.35 runEm)
      VertSub      -> (max 1 (quantEm 0.58 runEm), negate (quantEm 0.14 runEm))
    -- Synthesised small capitals at 80% (LibreOffice SMALL_CAPS_PERCENTAGE / Word).
    smallEm = max 1 (quantEm 0.8 scriptEm)
    rise    = clampTwip64 (scriptRise + clampSpacing (rpPosition rp))
    hScale  = max 1 (min 600 (rpScale rp))
    spacing = clampSpacing (rpSpacing rp)
    kern    = kernApplies rp
    caps    = rpCaps rp

    -- Walk txt in one O(n) pass, grouping adjacent CharSteps that share
    -- (FaceId, glyphEm) and building each GlyphRun immediately on group end.
    collect !i mPrev !prevSmall mSeg acc t = case T.uncons t of
      Nothing ->
        let acc' = case mSeg of
                     Nothing  -> acc
                     Just seg -> finishSeg seg : acc
        in reverse acc'
      Just (c, rest) ->
        let isZw      = zeroWidthChar c
            isMark    = not isZw && isClusterExtend c
            isNoSpace = isZw || isNonSpacingMark c
            (mFace, gids)
              | isZw = (scHead (chainForSlot chains (charSlot hint c)), [-1])
              | otherwise =
                  let prevForChar = if isMark then mPrev else Nothing
                  in case caps of
                       CapsNone ->
                         let (mf, g) = resolveCharWithPrev hint chains prevForChar c
                         in (mf, [g])
                       CapsAll -> resolveExpanded prevForChar (upperChars c)
                       CapsSmall
                         | isLower c -> resolveExpanded prevForChar (upperChars c)
                         | otherwise ->
                             let (mf, g) = resolveCharWithPrev hint chains prevForChar c
                             in (mf, [g])
            !fid      = faceIdOf mFace
            -- Inherit small-caps sizing on a combining mark only when it stayed
            -- attached to the preceding base's face; if it fell back to another
            -- face it starts a fresh GlyphRun and matches re-shaping the tail.
            useSmall  = caps == CapsSmall
                     && (if isMark then prevSmall && fid == faceIdOf mPrev else isLower c)
            !gEm      = if useSmall then smallEm else scriptEm
            mPrev'     = if isZw then Nothing else mFace
            !prevSmall' = if isMark then prevSmall else useSmall
            step       = CharStep i gids isZw isNoSpace isMark
        in case mSeg of
             Nothing ->
               collect (i + 1) mPrev' prevSmall' (Just (fid, mFace, gEm, i, 1, [step])) acc rest
             Just seg@(sfid, smf, sEm, sStart, sLen, sSteps)
               | sfid == fid && sEm == gEm ->
                   collect (i + 1) mPrev' prevSmall' (Just (sfid, smf, sEm, sStart, sLen + 1, step : sSteps)) acc rest
               | otherwise ->
                   collect (i + 1) mPrev' prevSmall' (Just (fid, mFace, gEm, i, 1, [step])) (finishSeg seg : acc) rest

    -- Resolve a case-expanded character (1+ code points) into one face so a
    -- single input character (e.g. 'ß' -> "SS") never splits across runs.
    resolveExpanded prevForChar [] = (prevForChar, [0])
    resolveExpanded prevForChar (u : us) =
      let (mf, g0) = resolveCharWithPrev hint chains prevForChar u
          extraG u' = case mf of
            Nothing -> 0
            Just f  -> maybe 0 id (glyphForChar (dfFont f) u')
      in (mf, g0 : map extraG us)

    -- Convert a reversed list of CharSteps for one (FaceId, grEm) segment into
    -- a finished GlyphRun with clusters, advances, kerning, scaling and spacing.
    finishSeg (fid, mFace, gEm, sStart, sLen, revSteps) =
      let steps = reverse revSteps
          pre   = buildClusters steps
          gs    = shapePre mFace gEm pre
          !w    = foldl' (\ !a g -> a + sgAdv g) 0 gs
      in GlyphRun
           { grFace    = fid
           , grEm      = gEm
           , grHScale  = hScale
           , grRise    = rise
           , grStart   = sStart
           , grLen     = sLen
           , grGlyphs  = gs
           , grWidth   = w
           , grMetrics = maybe (fallbackMetrics runEm) (`faceMetrics` runEm) mFace
           }

    -- Group each base CharStep with any immediately following combining marks
    -- in the same segment so sgChar/sgChars reflect grapheme clusters and sum
    -- to grLen.
    buildClusters [] = []
    buildClusters (s : rest) =
      let (marks, rest') = span csIsMark rest
          !clusterLen    = 1 + length marks
          !clusterStart  = csIdx s
          emitHead = case csGids s of
            []       -> []
            (g : gs) -> PreGlyph g (csIsZw s) (csIsNoSpace s) clusterStart clusterLen
                      : [ PreGlyph g' (csIsZw s) (csIsNoSpace s) clusterStart 0 | g' <- gs ]
          emitMark m = [ PreGlyph g' (csIsZw m) (csIsNoSpace m) clusterStart 0 | g' <- csGids m ]
      in emitHead ++ concatMap emitMark marks ++ buildClusters rest'

    shapePre mFace gEm = go
      where
        go [] = []
        go (p : rest) =
          let !adv
                | pgIsZw p = 0
                | otherwise =
                    let baseAdv = case mFace of
                          Nothing -> if pgIsNoSpace p then 0 else quantEm 0.5 gEm
                          Just f
                            | pgGid p == 0 -> quantEm (missingGlyphEm (dfFont f)) gEm
                            | otherwise -> quantEm (advanceEm (dfFont f) (pgGid p)) gEm
                        kAdv = case (mFace, rest) of
                          (Just f, p' : _)
                            | kern && not (pgIsZw p') && not (pgIsNoSpace p) ->
                                quantEm (kernEm (dfFont f) (pgGid p) (pgGid p')) gEm
                          _ -> 0
                        scaled = if hScale == 100
                                   then baseAdv + kAdv
                                   else mulDivT (baseAdv + kAdv) (fromIntegral hScale) 100
                        sp = if pgIsNoSpace p then 0 else spacing
                    in max 0 (min maxAdvance (scaled + sp))
          in ShapedGlyph (pgGid p) adv (pgChar p) (pgChars p) : go rest

-- | The advance, in ems, of a character the face has no glyph for (drawn
-- as glyph 0, the missing-glyph box): the face's own @.notdef@ advance,
-- held to between half an em and one em so the box is neither a sliver
-- (Nimbus Sans: 0.28 em) nor wider than a CJK ideograph.
missingGlyphEm :: Font -> Double
missingGlyphEm f = let e = advanceEm f 0 in if isNaN e then 0.5 else max 0.5 (min 1 e)

-- A glyph's advance in ems.
advanceEm :: Font -> Int -> Double
advanceEm f g = let Affine a _ _ _ _ _ = fontMatrix f in glyphAdvance f g * a

-- A pair's kerning in ems: GPOS when the font has it, else the legacy table.
kernEm :: Font -> Int -> Int -> Double
kernEm f g g' =
  let Affine a _ _ _ _ _ = fontMatrix f
      gpos = glyphGposKerning f g g'
  in (if gpos /= 0 then gpos else glyphKerning f g g') * a

-- | The width of a run's text: the sum of 'grWidth' over 'shapeRun'.
measureRun :: FaceTable -> RunProps -> Text -> Twip64
measureRun ft rp txt = foldl' (\ !acc r -> acc + grWidth r) 0 (shapeRun ft rp txt)

-- | The metrics a run contributes to a line when it has no text of its own
-- (an empty paragraph's mark, a tab, a break): those of the first face of
-- its 'SlotAscii' chain at the run's size.
runMetrics :: FaceTable -> RunProps -> LineMetrics
runMetrics ft rp = case faceChain ft (runFaceKey rp SlotAscii) of
  (f : _) -> faceMetrics f (emSize rp)
  [] -> fallbackMetrics (emSize rp)

-- | A face's vertical metrics at an em size, by the rule Word (Windows GDI /
-- DirectWrite) and LibreOffice (@ImplCalcLineSpacing@) share for TrueType and
-- OpenType fonts:
--
-- * When @OS\/2.fsSelection@ bit 7 (@USE_TYPO_METRICS@) is set and the
--   typographic metrics are well-formed (@sTypoAscender >= 0@,
--   @sTypoDescender <= 0@, and not both zero — LibreOffice @tdf#107605@):
--   use @sTypoAscender@, @-sTypoDescender@, and @max 0 sTypoLineGap@.
-- * Otherwise: start from @hhea@ (@Ascender@, @-Descender@, @max 0 LineGap@),
--   expand ascent and descent to at least @OS\/2@ @usWinAscent@ and
--   @usWinDescent@, and absorb any such expansion out of @hhea.LineGap@
--   (Windows GDI @tmExternalLeading@ and Word's @auto@ line spacing for
--   legacy fonts such as Times New Roman, Arial, Liberation and DejaVu).
-- * If a malformed font still yields zero height, fall back to the
--   conventional 0.8 \/ 0.2 em split.
--
-- Underline and strikeout geometry come from the font's @post@ and @OS\/2@
-- tables (already converted to stroke-centre positions in "Cmedit.FontCore").
faceMetrics :: DocFace -> Twip64 -> LineMetrics
faceMetrics f em0
  | em <= 0 = LineMetrics 0 0 0 0 1 0 1
  | fontUseTypoMetrics fnt && tAsc >= 0 && tDesc >= 0 && (tAsc > 0 || tDesc > 0) =
      mk tAsc tDesc (max 0 (fontTypoLineGap fnt))
  | a > 0 || d > 0 = mk a d g
  | otherwise = (fallbackMetrics em)
      { lmUlPos = ulPos, lmUlThick = ulThick
      , lmStPos = stPos, lmStThick = stThick }
  where
    em    = max 0 em0
    fnt   = dfFont f
    tAsc  = fontTypoAscent fnt
    tDesc = negate (fontTypoDescent fnt)
    a0    = max 0 (fontAscent fnt)
    d0    = max 0 (negate (fontDescent fnt))
    g0    = max 0 (fontLineGap fnt)
    a     = max a0 (max 0 (fontWinAscent fnt))
    d     = max d0 (max 0 (negate (fontWinDescent fnt)))
    g     = max 0 (g0 - ((a - a0) + (d - d0)))
    q x   = max 0 (quantEm x em)
    ulPos   = q (negate (fontUnderlinePos fnt))
    ulThick = max 1 (q (fontUnderlineThick fnt))
    stPos   = q (fontStrikePos fnt)
    stThick = max 1 (q (fontStrikeThick fnt))
    mk asc desc gap = LineMetrics
      { lmAscent  = q asc,  lmDescent = q desc, lmLineGap = q gap
      , lmUlPos   = ulPos,  lmUlThick = ulThick
      , lmStPos   = stPos,  lmStThick = stThick }

-- With no face: 0.8 em above, 0.2 below, the conventional rule positions.
fallbackMetrics :: Twip64 -> LineMetrics
fallbackMetrics em0 =
  let em = max 0 em0
  in LineMetrics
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

-- UAX #14 line-breaking classes for Western prose + CJK.
data LBClass
  = LbBK   -- ^ Mandatory break (VT, FF, U+2028, U+2029)
  | LbCR   -- ^ Carriage return (U+000D)
  | LbLF   -- ^ Line feed (U+000A)
  | LbNL   -- ^ Next line (U+0085)
  | LbCM   -- ^ Combining mark / variation selector / ZWJ
  | LbWJ   -- ^ Word joiner and non-breaking glue (U+00A0, U+2011, U+202F, U+2060, U+FEFF)
  | LbZW   -- ^ Zero-width space (U+200B)
  | LbSP   -- ^ Space (U+0020)
  | LbOP   -- ^ Western opening punctuation: (, [, {, ¡, ¿
  | LbCP   -- ^ Western closing parenthesis/bracket: ), ]
  | LbCL   -- ^ Western closing punctuation: }
  | LbQU   -- ^ Quotation marks: ", ', «, », ‘, ’, “, ”, ‹, ›, „, ‚
  | LbEX   -- ^ Western exclamation / interrogation: !, ?
  | LbIS   -- ^ Infix numeric separator: , . : ;
  | LbSY   -- ^ Break symbol (solidus): /
  | LbHY   -- ^ Hyphen-minus: -
  | LbBA   -- ^ Break after: SHY (U+00AD), U+2010, en-dash (U+2013), tab, Unicode spaces, |
  | LbB2   -- ^ Break opportunity before and after: em-dash (U+2014)
  | LbCB   -- ^ Contingent break opportunity: objectChar (U+FFFC)
  | LbIN   -- ^ Inseparable: leader dots / ellipsis (U+2024–U+2026)
  | LbPR   -- ^ Prefix numeric: currency prefixes, +, −, ±, #, \
  | LbPO   -- ^ Postfix numeric: %, ‰, °, ′, ″, ¢, ℃, ℉
  | LbNU   -- ^ Numeric digit
  | LbID   -- ^ East Asian / ideographic (CJK, kana, hangul, fullwidth; kinsoku via BreakRules)
  | LbAL   -- ^ Alphabetic and ordinary characters
  deriving (Eq)

lbClass :: Char -> LBClass
lbClass c
  | c == ' ' = LbSP
  | c == '\n' = LbLF
  | c == '\r' = LbCR
  | c == '\x2028' || c == '\x2029' || c == '\x000b' || c == '\x000c' = LbBK
  | c == '\x0085' = LbNL
  | c == '\x200b' = LbZW
  | c == '\x00a0' || c == '\x2011' || c == '\x202f' || c == '\x2060' || c == '\xfeff' = LbWJ
  | c == objectChar = LbCB
  | c == '-' = LbHY
  | c == '/' = LbSY
  | c == '\x2014' = LbB2
  | c == '\x00ad' || c == '\x2010' || c == '\x2013' || c == '\t' || c == '|'
      || c == '\x2027' || c == '\x1680' || c == '\x205f' || c == '\x3000'
      || (o >= 0x2000 && o <= 0x200a) = LbBA
  | c == '(' || c == '[' || c == '{' || c == '\x00a1' || c == '\x00bf' = LbOP
  | c == ')' || c == ']' = LbCP
  | c == '}' = LbCL
  | c == '!' || c == '?' = LbEX
  | c == ',' || c == '.' || c == ':' || c == ';' = LbIS
  | c == '"' || c == '\'' || c == '\x00ab' || c == '\x00bb'
      || (o >= 0x2018 && o <= 0x201f)
      || c == '\x2039' || c == '\x203a' = LbQU
  | c == '\x2024' || c == '\x2025' || c == '\x2026' || c == '\xfe19' = LbIN
  | c == '$' || c == '+' || c == '#' || c == '\\'
      || c == '\x00a3' || c == '\x00a5' || c == '\x00b1'
      || c == '\x20ac' || c == '\x20a9' || c == '\x20b9' || c == '\x20bd'
      || c == '\x2116' || c == '\x2212' = LbPR
  | c == '%' || c == '\x00a2' || c == '\x00b0'
      || c == '\x2030' || c == '\x2031' || c == '\x2032' || c == '\x2033'
      || c == '\x2103' || c == '\x2109' = LbPO
  | (c >= '0' && c <= '9') || cat == DecimalNumber = LbNU
  | c == '\x200d' || cat == NonSpacingMark || cat == SpacingCombiningMark || cat == EnclosingMark = LbCM
  | charSlot HintDefault c == SlotEastAsia = LbID
  | otherwise = LbAL
  where
    o = ord c
    cat = generalCategory c

-- State carried between characters since the most recent break opportunity.
-- Reset unconditionally to 'initLBState' on every 'BreakAllowed' /
-- 'BreakMandatory' so the suffix property holds by construction.
data LBState = LBState
  { lbBase     :: !LBClass   -- ^ Last non-CM, non-SP class (or LbSP if segment began with SP).
  , lbPrev     :: !LBClass   -- ^ Immediately preceding character's class.
  , lbPrevChar :: !Char      -- ^ Last non-CM character (for brNoEnd kinsoku checks).
  , lbHadSp    :: !Bool      -- ^ Whether one or more SP intervened since lbBase.
  }

initLBState :: Char -> LBState
initLBState c = case lbClass c of
  LbCM -> LBState LbAL LbCM c False   -- UAX #14 LB10: leading CM behaves as AL
  LbSP -> LBState LbSP LbSP c True
  cls  -> LBState cls  cls  c False

advanceLBState :: LBState -> Char -> LBState
advanceLBState st c = case lbClass c of
  LbCM -> st { lbPrev = LbCM }        -- UAX #14 LB9: CM inherits base class & char
  LbSP -> st { lbPrev = LbSP, lbHadSp = True }
  cls  -> LBState cls cls c False

-- UAX #14 subset + CJK kinsoku decision for the boundary before @b@.
-- Returns 0 (NoBreak), 1 (BreakAllowed), or 2 (BreakMandatory).
stepBreak :: BreakRules -> LBState -> Char -> Word8
stepBreak rules st b
  -- LB4, LB5: Mandatory breaks after BK, LF, NL, and CR (except CR × LF).
  | prev == LbBK || prev == LbLF || prev == LbNL = 2
  | prev == LbCR = if cb == LbLF then 0 else 2
  -- LB6: Never break before mandatory break characters.
  | cb == LbBK || cb == LbCR || cb == LbLF || cb == LbNL = 0
  -- LB9 + contract: Never break inside a grapheme cluster (before CM/ZWJ).
  | cb == LbCM = 0
  -- LB7: Never break before SP or ZW.
  | cb == LbSP || cb == LbZW = 0
  -- LB11, LB12 + contract: Never break before or after NBSP / NBHY / WJ / NNBSP / BOM.
  | prev == LbWJ || (base == LbWJ && not hadSp) || cb == LbWJ = 0
  -- LB8: Break after ZW followed by optional spaces.
  | base == LbZW = 1
  -- LB14–LB17: Pairs that prohibit breaking even across intervening spaces.
  | base == LbOP = 0
  | base == LbQU && cb == LbOP = 0
  | (base == LbCL || base == LbCP) && S.member b (brNoStart rules) = 0
  | base == LbB2 && cb == LbB2 = 0
  -- LB13: Never break before Western closing/exclamation/infix/slash punctuation.
  | cb == LbCL || cb == LbCP || cb == LbEX || cb == LbIS || cb == LbSY = 0
  -- LB18: Break after spaces.
  | hadSp = 1
  -- Kinsoku rules (applied to all non-space-separated pairs).
  | S.member b (brNoStart rules) = 0
  | S.member (lbPrevChar st) (brNoEnd rules) = 0
  -- LB19: Do not break before or after quotation marks.
  | base == LbQU || cb == LbQU = 0
  -- LB20: Break on either side of objectChar (U+FFFC).
  | base == LbCB || cb == LbCB = 1
  -- LB21, LB22: Do not break before BA, HY, or IN (ellipsis).
  | cb == LbBA || cb == LbHY || cb == LbIN = 0
  -- LB23, LB25: Numbers, their prefixes/postfixes, and numeric hyphens/slashes.
  | cb == LbNU && (base == LbHY || base == LbSY || base == LbIS || base == LbNU
                    || base == LbPR || base == LbPO || base == LbAL) = 0
  | base == LbNU && (cb == LbNU || cb == LbPR || cb == LbPO || cb == LbAL) = 0
  | (base == LbCL || base == LbCP) && (cb == LbPR || cb == LbPO) = 0
  -- LB24: Do not break between numeric prefix/postfix and letters.
  | (base == LbPR || base == LbPO) && cb == LbAL = 0
  | base == LbAL && (cb == LbPR || cb == LbPO) = 0
  -- LB23a: Prefix before ideograph, ideograph before postfix.
  | base == LbPR && cb == LbID = 0
  | base == LbID && cb == LbPO = 0
  -- Break after hyphen, break-after (soft hyphen, en-dash, tab, …), or slash.
  | base == LbHY || base == LbBA || base == LbSY = 1
  -- Break before or after em-dash (B2 × B2 was already rejected above).
  | base == LbB2 || cb == LbB2 = 1
  -- CJK / ideographic character-level breaks (kinsoku already enforced above).
  | base == LbID || cb == LbID = 1
  -- Western word interiors (AL × AL, IS × AL, AL × OP, CP × AL, etc.).
  | otherwise = 0
  where
    !cb    = lbClass b
    !base  = lbBase st
    !prev  = lbPrev st
    !hadSp = lbHadSp st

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
-- whole text's classes at the same characters: every 'BreakAllowed' or
-- 'BreakMandatory' resets the state machine so no rule looks back past the
-- previous break opportunity.
--
-- Guarantees: the end is 'BreakMandatory' and offset 0 otherwise
-- 'NoBreak'; a break is never reported inside a grapheme cluster (before a
-- combining mark); after U+2028, U+2029 or a newline the class is
-- 'BreakMandatory'; never after U+00A0, U+2011 or U+2060, nor before them.
lineBreaks :: BreakRules -> Text -> Breaks
lineBreaks rules txt = Breaks $ runSTUArray $ do
  let !n = T.length txt
  arr <- newArray (0, n) (0 :: Word8)
  case T.uncons txt of
    Nothing -> do
      writeArray arr 0 2
      pure arr
    Just (c0, rest0) -> do
      let go !i !st t = case T.uncons t of
            Nothing -> writeArray arr i 2
            Just (c, rest) -> do
              let !opp = stepBreak rules st c
                  !st' = if opp == 0 then advanceLBState st c else initLBState c
              writeArray arr i opp
              go (i + 1) st' rest
      go 1 (initLBState c0) rest0
      pure arr
