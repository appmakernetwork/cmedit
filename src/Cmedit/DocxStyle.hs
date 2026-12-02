{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# OPTIONS_GHC -fno-omit-yields #-}
{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE OverloadedStrings #-}
-- | Styles, themes, settings and the font table of a Word package (plan
-- 0043 §3.1, workstream A): everything the style cascade needs, as /partial/
-- property records that merge, and the functions that finalise a merged
-- partial into "Cmedit.DocModel"'s resolved 'RunProps' and 'ParProps'.
--
-- __Partial records are the whole design.__ OOXML inherits property by
-- property, attribute by attribute (a style sets @w:ind w:left@, the
-- paragraph sets @w:ind w:hanging@, and both apply), so each level of the
-- cascade is read into a record of 'Maybe's ('RPr', 'PPr', 'TblP', 'TcP')
-- and the cascade is a right-biased merge ('<>': the right operand wins
-- wherever it says anything). Tab stops are the exception and /accumulate/
-- (set and clear operations, applied in order). Only the finished merge is
-- turned into a model record, once, by 'finalRun' \/ 'finalPar'.
--
-- The partial records hold only 'Ord'-able primitives (attribute text,
-- integers, packed 8-bit colours): the parser memoises resolution on them
-- and interns the results.
--
-- Colours are resolved against the theme as they are read, so a partial
-- record never holds a theme reference: @w:themeColor@ with
-- @w:themeTint@\/@w:themeShade@ (HSL luminance, as Word applies them), and
-- DrawingML's @a:schemeClr@ with @lumMod@\/@lumOff@\/@tint@\/@shade@\/@alpha@
-- ('dmlColor').
--
-- __Style chains are cycle-safe and bounded__: a @basedOn@ chain stops at
-- the first style already visited, at a style of another type, or at
-- 'maxStyleDepth' (plan §7).
module Cmedit.DocxStyle
  ( -- * Colours
    ColorI
  , autoColor
  , packColor
  , unpackColor
  , hexColorI
  , themeColorNamed
  , readColorAttrs
  , readShd
  , dmlColor
  , highlightColor
    -- * Theme
  , ThemeInfo(..)
  , defaultThemeInfo
  , parseTheme
  , themeFontName
    -- * Settings
  , SettingsInfo(..)
  , defaultSettingsInfo
  , parseSettings
  , readNoteProps
  , readNumFmt
    -- * Font table
  , parseFontTable
    -- * Partial properties
  , FontRef(..)
  , RPr(..)
  , emptyRPr
  , readRPr
  , BdrP(..)
  , readBdr
  , TabOp(..)
  , PPr(..)
  , emptyPPr
  , readPPr
  , TblP(..)
  , emptyTblP
  , readTblPr
  , TcP(..)
  , emptyTcP
  , readTcPr
  , CondP(..)
    -- * Styles
  , StyleDef(..)
  , Styles(..)
  , emptyStyles
  , parseStyles
  , styleOf
  , effStyle
  , EffStyle(..)
  , emptyEff
    -- * Finalising
  , finalRun
  , finalFonts
  , finalPar
  , finalBorder
  , clampIndent
  ) where

import Data.Bits ((.&.), (.|.), shiftL, shiftR)
import Data.Char (isHexDigit, digitToInt)
import Data.List (foldl', sortOn)
import qualified Data.Map.Strict as M
import qualified Data.Map as ML
import Data.Maybe (fromMaybe, isJust, mapMaybe)
import qualified Data.Set as S
import Data.Text (Text)
import qualified Data.Text as T

import Cmedit.DocModel
import Cmedit.Scene (Color(..))
import Cmedit.XmlNs

------------------------------------------------------------------------------
-- Colours

-- | A colour packed as @0xAARRGGBB@ with 8-bit channels (alpha 255 is
-- opaque), or 'autoColor' (-1): \"auto\" for a text colour, \"none\" for a
-- fill. Comparable, which a memo key needs.
type ColorI = Int

autoColor :: ColorI
autoColor = -1

packColor :: Color -> ColorI
packColor (Color r g b a) = (ch a `shiftL` 24) .|. (ch r `shiftL` 16) .|. (ch g `shiftL` 8) .|. ch b
  where ch x | isNaN x = 0
             | otherwise = max 0 (min 255 (round (x * 255) :: Int))

unpackColor :: ColorI -> Maybe Color
unpackColor c
  | c < 0 = Nothing
  | otherwise = Just (Color (ch 16) (ch 8) (ch 0) (fromIntegral ((c `shiftR` 24) .&. 255) / 255))
  where ch s = fromIntegral ((c `shiftR` s) .&. 255) / 255

rgbI :: Int -> Int -> Int -> ColorI
rgbI r g b = 0xff000000 .|. (r `shiftL` 16) .|. (g `shiftL` 8) .|. b

-- | A six-digit hexadecimal colour, opaque; 'Nothing' for anything else
-- (@auto@ included).
hexColorI :: Text -> Maybe ColorI
hexColorI t = fmap packColor (readHexColor t)

-- | A theme colour by the name WordprocessingML uses in @w:themeColor@ and
-- @w:themeFill@ (and DrawingML in @a:schemeClr@).
themeColorNamed :: Theme -> Text -> Maybe Color
themeColorNamed th n = case n of
  "dark1" -> Just (thDk1 th); "text1" -> Just (thDk1 th); "dk1" -> Just (thDk1 th); "tx1" -> Just (thDk1 th)
  "light1" -> Just (thLt1 th); "background1" -> Just (thLt1 th); "lt1" -> Just (thLt1 th); "bg1" -> Just (thLt1 th)
  "dark2" -> Just (thDk2 th); "text2" -> Just (thDk2 th); "dk2" -> Just (thDk2 th); "tx2" -> Just (thDk2 th)
  "light2" -> Just (thLt2 th); "background2" -> Just (thLt2 th); "lt2" -> Just (thLt2 th); "bg2" -> Just (thLt2 th)
  "hyperlink" -> Just (thHlink th); "hlink" -> Just (thHlink th)
  "followedHyperlink" -> Just (thFolHlink th); "folHlink" -> Just (thFolHlink th)
  _ | Just k <- T.stripPrefix "accent" n, [(i, "")] <- reads (T.unpack k), i >= 1, i <= (6 :: Int) ->
        case drop (i - 1) (thAccents th) of
          (c : _) -> Just c
          [] -> Nothing
    | otherwise -> Nothing

-- RGB <-> HSL, components in [0,1].
toHsl :: Color -> (Double, Double, Double)
toHsl (Color r g b _) =
  let mx = maximum [r, g, b]; mn = minimum [r, g, b]
      l = (mx + mn) / 2
      d = mx - mn
  in if d <= 1e-12 then (0, 0, l)
     else let s = if l > 0.5 then d / (2 - mx - mn) else d / (mx + mn)
              h | mx == r = (g - b) / d + (if g < b then 6 else 0)
                | mx == g = (b - r) / d + 2
                | otherwise = (r - g) / d + 4
          in (h / 6, s, l)

fromHsl :: Double -> (Double, Double, Double) -> Color
fromHsl a (h, s, l)
  | s <= 1e-12 = Color l l l a
  | otherwise =
      let q = if l < 0.5 then l * (1 + s) else l + s - l * s
          p = 2 * l - q
          hue t0 = let t = t0 - fromIntegral (floor t0 :: Int)
                   in if t < 1 / 6 then p + (q - p) * 6 * t
                      else if t < 1 / 2 then q
                      else if t < 2 / 3 then p + (q - p) * (2 / 3 - t) * 6
                      else p
      in Color (hue (h + 1 / 3)) (hue h) (hue (h - 1 / 3)) a

clamp01 :: Double -> Double
clamp01 x | isNaN x = 0
          | otherwise = max 0 (min 1 x)

alphaOf :: Color -> Double
alphaOf (Color _ _ _ a) = a

-- | @w:color@ \/ @w:fill@-style attributes on an element: the theme colour
-- (@themeColor@ + @themeTint@ \/ @themeShade@, hex bytes) when it names one
-- the theme has, else the hexadecimal value; 'autoColor' for @auto@.
-- 'Nothing' when the element says nothing usable. The attribute names are
-- given: @("color", "themeColor", "themeTint", "themeShade")@ or
-- @("fill", "themeFill", "themeFillTint", "themeFillShade")@.
readColorAttrs :: Theme -> (Text, Text, Text, Text) -> Element -> Maybe ColorI
readColorAttrs th (vN, thN, tintN, shadeN) e =
  case ownAttr thN e >>= themeColorNamed th . T.strip of
    Just c ->
      let byte n = ownAttr n e >>= hexByte
          c1 = case byte tintN of
            Just t -> let (h, s, l) = toHsl c in fromHsl (alphaOf c) (h, s, l * t + (1 - t))
            Nothing -> c
          c2 = case byte shadeN of
            Just sh -> let (h, s, l) = toHsl c1 in fromHsl (alphaOf c1) (h, s, l * sh)
            Nothing -> c1
      in Just (packColor c2)
    Nothing -> case fmap T.strip (ownAttr vN e) of
      Just v | T.toLower v == "auto" -> Just autoColor
             | otherwise -> hexColorI v
      Nothing -> Nothing
  where
    hexByte t = let s = T.strip t in
      if T.length s == 2 && T.all isHexDigit s
        then Just (fromIntegral (T.foldl' (\a ch -> a * 16 + digitToInt ch) 0 s) / 255 :: Double)
        else Nothing

-- | @w:shd@ blended to one colour: a @clear@ pattern is its fill, @solid@
-- its pattern colour, @pctN@ the pattern colour at N% over the fill (white
-- when the fill is auto), @nil@ nothing. Other patterns (stripes, crosses)
-- are their fill. 'autoColor' when nothing is painted.
readShd :: Theme -> Element -> ColorI
readShd th e =
  let pat = maybe "clear" (T.toLower . T.strip) (ownAttr "val" e)
      fill = readColorAttrs th ("fill", "themeFill", "themeFillTint", "themeFillShade") e
      fg = readColorAttrs th ("color", "themeColor", "themeTint", "themeShade") e
      fillC = case fill of
        Just c | c >= 0 -> Just c
        _ -> Nothing
      fgC = case fg of
        Just c | c >= 0 -> c
        _ -> rgbI 0 0 0
  in case pat of
       "nil" -> autoColor
       "none" -> autoColor
       "clear" -> fromMaybe autoColor fillC
       "solid" -> fgC
       _ | Just n <- T.stripPrefix "pct" pat, [(p, "")] <- reads (T.unpack n) ->
             blend (max 0 (min 100 (p :: Int))) fgC (fromMaybe (rgbI 255 255 255) fillC)
         | otherwise -> fromMaybe autoColor fillC
  where
    blend p a b =
      let ch c s = (c `shiftR` s) .&. 255
          mix s = (ch a s * p + ch b s * (100 - p) + 50) `div` 100
      in rgbI (mix 16) (mix 8) (mix 0)

-- | The 16 fixed @w:highlight@ colours; 'Nothing' for @none@ and anything
-- unknown.
highlightColor :: Text -> Maybe ColorI
highlightColor n = case T.strip n of
  "black" -> j 0 0 0; "blue" -> j 0 0 255; "cyan" -> j 0 255 255; "green" -> j 0 255 0
  "magenta" -> j 255 0 255; "red" -> j 255 0 0; "yellow" -> j 255 255 0; "white" -> j 255 255 255
  "darkBlue" -> j 0 0 128; "darkCyan" -> j 0 128 128; "darkGreen" -> j 0 128 0
  "darkMagenta" -> j 128 0 128; "darkRed" -> j 128 0 0; "darkYellow" -> j 128 128 0
  "darkGray" -> j 128 128 128; "lightGray" -> j 192 192 192
  _ -> Nothing
  where j r g b = Just (rgbI r g b)

-- | A DrawingML colour element's colour: the first of @a:srgbClr@,
-- @a:sysClr@ (its @lastClr@), @a:schemeClr@, @a:prstClr@ (a few names),
-- @a:scrgbClr@ or @a:hslClr@ among the element itself and its children,
-- with its transforms applied in order (@lumMod@, @lumOff@, @tint@,
-- @shade@, @satMod@, @alpha@, …). Total; NaN-free.
dmlColor :: Theme -> Element -> Maybe Color
dmlColor th e0 = case [ c | c <- e0 : childElems e0, elNs c == NsA, isJust (base c) ] of
  (c : _) -> fmap (\b -> foldl' xform b (childElems c)) (base c)
  [] -> Nothing
  where
    base c = case elLocal c of
      "srgbClr" -> valOf c >>= readHexColor
      "sysClr" -> (ownAttr "lastClr" c >>= readHexColor)
                  `orElse` (case valOf c of
                              Just "window" -> Just (Color 1 1 1 1)
                              Just "windowText" -> Just (Color 0 0 0 1)
                              _ -> Nothing)
      "schemeClr" -> valOf c >>= themeColorNamed th . T.strip
      "prstClr" -> case valOf c of
        Just "black" -> Just (Color 0 0 0 1); Just "white" -> Just (Color 1 1 1 1)
        Just "red" -> Just (Color 1 0 0 1); Just "green" -> Just (Color 0 0.5 0 1)
        Just "blue" -> Just (Color 0 0 1 1); Just "yellow" -> Just (Color 1 1 0 1)
        Just "gray" -> Just (Color 0.5 0.5 0.5 1)
        _ -> Nothing
      "scrgbClr" -> do
        r <- ownAttr "r" c >>= readPct100k
        g <- ownAttr "g" c >>= readPct100k
        b <- ownAttr "b" c >>= readPct100k
        let s x = clamp01 (fromLin (fromIntegral x / 100000))
        Just (Color (s r) (s g) (s b) 1)
      "hslClr" -> do
        h <- ownAttr "hue" c >>= readInt
        s <- ownAttr "sat" c >>= readPct100k
        l <- ownAttr "lum" c >>= readPct100k
        Just (fromHsl 1 (fromIntegral (h `mod` 21600000) / 21600000, clamp01 (pc s), clamp01 (pc l)))
      _ -> Nothing
    orElse (Just a) _ = Just a
    orElse Nothing b = b
    pc :: Int -> Double
    pc x = fromIntegral x / 100000
    amount t = fmap pc (valOf t >>= readPct100k)
    xform col@(Color r g b a) t = case (elLocal t, amount t) of
      ("lumMod", Just v) -> hsl col (\(h, s, l) -> (h, s, clamp01 (l * v)))
      ("lumOff", Just v) -> hsl col (\(h, s, l) -> (h, s, clamp01 (l + v)))
      ("satMod", Just v) -> hsl col (\(h, s, l) -> (h, clamp01 (s * v), l))
      ("satOff", Just v) -> hsl col (\(h, s, l) -> (h, clamp01 (s + v), l))
      ("alpha", Just v) -> Color r g b (clamp01 v)
      ("alphaMod", Just v) -> Color r g b (clamp01 (a * v))
      ("alphaOff", Just v) -> Color r g b (clamp01 (a + v))
      -- Office applies tint and shade in linear light.
      ("tint", Just v) -> lin col (\x -> x * v + (1 - v))
      ("shade", Just v) -> lin col (\x -> x * v)
      ("inv", _) -> Color (1 - r) (1 - g) (1 - b) a
      ("gray", _) -> let y = 0.2126 * r + 0.7152 * g + 0.0722 * b in Color y y y a
      _ -> col
    hsl col f = fromHsl (alphaOf col) (f (toHsl col))
    lin (Color r g b a) f = Color (go r) (go g) (go b) a
      where go x = clamp01 (fromLin (clamp01 (f (toLin x))))
    toLin x | x <= 0.04045 = x / 12.92
            | otherwise = ((x + 0.055) / 1.055) ** 2.4
    fromLin x | x <= 0.0031308 = x * 12.92
              | otherwise = 1.055 * (x ** (1 / 2.4)) - 0.055

------------------------------------------------------------------------------
-- Theme

-- | The theme as the parser needs it: the model's 'Theme', the per-script
-- fonts of the major and minor schemes (@a:font script="Jpan"@), and the
-- theme part's root for workstream D's format-scheme lookups.
data ThemeInfo = ThemeInfo
  { tiTheme        :: !Theme
  , tiMajorScripts :: !(M.Map Text Text)
  , tiMinorScripts :: !(M.Map Text Text)
  , tiRoot         :: !(Maybe Element)
  , tiLangEA       :: !(Maybe Text)   -- ^ @w:themeFontLang w:eastAsia@ from the settings.
  , tiLangBidi     :: !(Maybe Text)
  }

defaultThemeInfo :: ThemeInfo
defaultThemeInfo = ThemeInfo defaultTheme M.empty M.empty Nothing Nothing Nothing

-- | Read an @a:theme@ root. Anything missing keeps 'defaultTheme''s value.
parseTheme :: Element -> ThemeInfo
parseTheme root =
  let te = child NsA "themeElements" root
      cs = te >>= child NsA "clrScheme"
      scheme n = cs >>= child NsA n >>= dmlColor defaultTheme
      d = defaultTheme
      acc i = fromMaybe (thAccents d !! (i - 1)) (scheme (T.pack ("accent" ++ show i)))
      fs = te >>= child NsA "fontScheme"
      face which tag = fromMaybe T.empty (fs >>= child NsA which >>= child NsA tag >>= ownAttr "typeface")
      scripts which = M.fromList
        [ (s, f) | Just fe <- [fs >>= child NsA which], c <- children NsA "font" fe
                 , Just s <- [ownAttr "script" c], Just f <- [ownAttr "typeface" c], not (T.null f) ]
      orD x y = if T.null x then y else x
      th = Theme
        { thMajorLatin = face "majorFont" "latin" `orD` thMajorLatin d
        , thMinorLatin = face "minorFont" "latin" `orD` thMinorLatin d
        , thMajorEA = face "majorFont" "ea", thMinorEA = face "minorFont" "ea"
        , thMajorCs = face "majorFont" "cs", thMinorCs = face "minorFont" "cs"
        , thDk1 = fromMaybe (thDk1 d) (scheme "dk1"), thLt1 = fromMaybe (thLt1 d) (scheme "lt1")
        , thDk2 = fromMaybe (thDk2 d) (scheme "dk2"), thLt2 = fromMaybe (thLt2 d) (scheme "lt2")
        , thAccents = map acc [1 .. 6]
        , thHlink = fromMaybe (thHlink d) (scheme "hlink")
        , thFolHlink = fromMaybe (thFolHlink d) (scheme "folHlink") }
  in ThemeInfo th (scripts "majorFont") (scripts "minorFont") (Just root) Nothing Nothing

-- | The face a theme font reference names (@w:asciiTheme="minorHAnsi"@),
-- empty when the theme has none. An empty East Asian or complex-script
-- face falls back to the theme's script font for the document's theme
-- language (@w:themeFontLang@), as Word does.
themeFontName :: ThemeInfo -> Text -> Text
themeFontName ti ref =
  let th = tiTheme ti
      major = "major" `T.isPrefixOf` ref
      latin = if major then thMajorLatin th else thMinorLatin th
      scripts = if major then tiMajorScripts ti else tiMinorScripts ti
      byLang l = M.lookup (langScript l) scripts
      ea = (if major then thMajorEA th else thMinorEA th) `orElse` (tiLangEA ti >>= byLang)
      cs = (if major then thMajorCs th else thMinorCs th) `orElse` (tiLangBidi ti >>= byLang)
  in case T.drop 5 ref of
       "Ascii" -> latin
       "HAnsi" -> latin
       "EastAsia" -> ea
       "Bidi" -> cs
       _ -> latin
  where
    orElse t m = if T.null t then fromMaybe T.empty m else t
    langScript l = case T.toLower (T.take 5 l) of
      x | "ja" `T.isPrefixOf` x -> "Jpan"
        | "ko" `T.isPrefixOf` x -> "Hang"
        | x `elem` ["zh-tw", "zh-hk", "zh-mo"] -> "Hant"
        | "zh" `T.isPrefixOf` x -> "Hans"
        | "ar" `T.isPrefixOf` x -> "Arab"
        | "he" `T.isPrefixOf` x -> "Hebr"
        | "th" `T.isPrefixOf` x -> "Thai"
        | otherwise -> T.empty

------------------------------------------------------------------------------
-- Settings

data SettingsInfo = SettingsInfo
  { siSettings  :: !DocSettings
  , siMathFont  :: !Text
  , siDisplayBg :: !Bool
  , siGutterTop :: !Bool
  , siFootPr    :: !NoteProps
  , siEndPr     :: !NoteProps
  , siLangEA    :: !(Maybe Text)
  , siLangBidi  :: !(Maybe Text)
  , siNotes     :: ![String]
  }

defaultSettingsInfo :: SettingsInfo
defaultSettingsInfo = SettingsInfo
  { siSettings = defaultSettings { setCompatMode = 0 }, siMathFont = "Cambria Math"
  , siDisplayBg = False, siGutterTop = False
  , siFootPr = defaultFootnoteProps, siEndPr = defaultEndnoteProps
  , siLangEA = Nothing, siLangBidi = Nothing, siNotes = [] }

-- | Read @w:settings@.
parseSettings :: Element -> SettingsInfo
parseSettings root =
  let on n = maybe False (readOnOff . valOf) (child NsW n root)
      compat = child NsW "compat" root
      cflag n = maybe False (\c -> maybe False (readOnOff . valOf) (child NsW n c)) compat
      mode = case compat of
        Nothing -> 0
        Just c -> case [ v | s <- children NsW "compatSetting" c
                           , ownAttr "name" s == Just "compatibilityMode"
                           , Just v <- [ownAttr "val" s >>= readInt] ] of
          (v : _) -> max 0 (min 100 v)
          [] -> 0
      tab = case childVal NsW "defaultTabStop" root >>= readTwips of
        Just t | t > 0 -> min maxIndent t
        _ -> twipsT 720
      kinsokuOff = cflag "doNotUseEastAsianBreakRules"
      lb n = maybe T.empty (\e -> T.copy (fromMaybe T.empty (valOf e))) (child NsW n root)
      s = defaultSettings
        { setDefaultTab = tab
        , setEvenAndOdd = on "evenAndOddHeaders"
        , setMirrorMargins = on "mirrorMargins"
        , setCompatMode = mode
        , setNoteNoKinsoku = kinsokuOff
        , setNoBreakBefore = lb "noLineBreaksBefore"
        , setNoBreakAfter = lb "noLineBreaksAfter"
        , setSplitPgBreakAndParaMark = cflag "splitPgBreakAndParaMark"
        , setDoNotExpandShiftReturn = cflag "doNotExpandShiftReturn"
        , setUlTrailSpace = cflag "ulTrailSpace"
        , setNoColumnBalance = cflag "noColumnBalance"
        , setAdjustLineHeightInTable = cflag "adjustLineHeightInTable"
        , setAllowSpaceOfSameStyleInTable = cflag "allowSpaceOfSameStyleInTable"
        , setUseFELayout = cflag "useFELayout"
          -- Word writes it under w:compat; accept it at the top level too.
        , setNoHtmlParaSpacing = cflag "doNotUseHTMLParagraphAutoSpacing" || on "doNotUseHTMLParagraphAutoSpacing" }
      mathFont = case descend [(NsM, "mathPr"), (NsM, "mathFont")] root >>= valOf of
        Just f | not (T.null (T.strip f)) -> T.copy (T.strip f)
        _ -> "Cambria Math"
      lang = child NsW "themeFontLang" root
      langA n = lang >>= ownAttr n >>= \v -> if T.null v then Nothing else Just (T.copy v)
      fpr = maybe defaultFootnoteProps (readNoteProps defaultFootnoteProps) (child NsW "footnotePr" root)
      epr = maybe defaultEndnoteProps (readNoteProps defaultEndnoteProps) (child NsW "endnotePr" root)
      notes = [ "line numbering is not shown" | False ]
  in SettingsInfo s mathFont (on "displayBackgroundShape") (on "gutterAtTop") fpr epr
       (langA "eastAsia") (langA "bidi") notes

-- | @w:footnotePr@ \/ @w:endnotePr@ over inherited properties.
readNoteProps :: NoteProps -> Element -> NoteProps
readNoteProps np e =
  let pos = case childVal NsW "pos" e of
        Just "pageBottom" -> Just NpPageBottom
        Just "beneathText" -> Just NpPageBottom
        Just "sectEnd" -> Just NpSectEnd
        Just "docEnd" -> Just NpDocEnd
        _ -> Nothing
      fmt = fmap (fst . readNumFmt) (childVal NsW "numFmt" e)
      start = childVal NsW "numStart" e >>= readInt
      restart = case childVal NsW "numRestart" e of
        Just "continuous" -> Just NrContinuous
        Just "eachSect" -> Just NrEachSect
        Just "eachPage" -> Just NrEachPage
        _ -> Nothing
  in np { npPos = fromMaybe (npPos np) pos
        , npFmt = fromMaybe (npFmt np) fmt
        , npStart = maybe (npStart np) (max 0 . min 32767) start
        , npRestart = fromMaybe (npRestart np) restart }

-- | A @w:numFmt@ value as one of the model's formats, and whether the
-- model has it (an unknown or East Asian format is shown as decimal; the
-- caller notes it).
readNumFmt :: Text -> (NumFmt, Bool)
readNumFmt v = case T.strip v of
  "decimal" -> (NfDecimal, True)
  "decimalZero" -> (NfDecimalZero, True)
  "lowerLetter" -> (NfLowerLetter, True)
  "upperLetter" -> (NfUpperLetter, True)
  "lowerRoman" -> (NfLowerRoman, True)
  "upperRoman" -> (NfUpperRoman, True)
  "chicago" -> (NfChicago, True)
  "bullet" -> (NfBullet, True)
  "none" -> (NfNone, True)
  "ordinal" -> (NfDecimal, False)
  "cardinalText" -> (NfDecimal, False)
  "ordinalText" -> (NfDecimal, False)
  _ -> (NfDecimal, False)

------------------------------------------------------------------------------
-- Font table

-- | Read @w:fonts@: each font's description (at most 256) and its embedded
-- programs (at most 'maxEmbeddedFonts'), with the font table part's
-- relationships resolving @r:id@. An embedded font whose relationship is
-- external or missing is left out.
parseFontTable :: RelLookup -> Element -> ([FontInfo], [EmbeddedFont])
parseFontTable rels root =
  let fonts = take 256 (children NsW "font" root)
      info f = do
        name <- attr NsW "name" f
        let nm = T.copy (T.strip name)
            alts = case childVal NsW "altName" f of
              Just a -> [ T.copy x | x <- map T.strip (T.splitOn "," a), not (T.null x) ]
              Nothing -> []
            generic = case childVal NsW "family" f of
              Just "roman" -> FgRoman; Just "swiss" -> FgSwiss; Just "modern" -> FgModern
              Just "script" -> FgScript; Just "decorative" -> FgDecorative
              _ -> FgAuto
            pitch = case childVal NsW "pitch" f of
              Just "fixed" -> FpFixed; Just "variable" -> FpVariable; _ -> FpDefault
            symbol = maybe False ((== "02") . T.strip) (childVal NsW "charset" f)
        if T.null nm then Nothing else Just (FontInfo nm (take 16 alts) generic pitch symbol)
      embeds f = case attr NsW "name" f of
        Nothing -> []
        Just name ->
          [ EmbeddedFont (T.copy (T.strip name)) b i (T.copy part) (T.copy key)
          | (tag, b, i) <- [ ("embedRegular", False, False), ("embedBold", True, False)
                           , ("embedItalic", False, True), ("embedBoldItalic", True, True) ]
          , Just e <- [child NsW tag f]
          , Just rid <- [attr NsR "id" e]
          , RelPart part _ <- [rels rid]
          , let key = fromMaybe T.empty (ownAttr "fontKey" e) ]
  in (mapMaybe info fonts, take maxEmbeddedFonts (concatMap embeds fonts))

------------------------------------------------------------------------------
-- Partial run properties

-- | A font slot as written: a family name, or a theme font reference
-- (@minorHAnsi@), resolved only when the run is finalised.
data FontRef = FrName !Text | FrTheme !Text
  deriving (Eq, Ord, Show)

-- | Run properties as one level of the cascade states them. Lengths are
-- layout units; colours are 'ColorI' ('autoColor' for auto \/ none).
data RPr = RPr
  { rAscii, rHAnsi, rEA, rCs :: !(Maybe FontRef)
  , rHint      :: !(Maybe Text)
  , rSize      :: !(Maybe Int)        -- ^ Half-points.
  , rB, rI     :: !(Maybe Bool)
  , rCaps, rSmall :: !(Maybe Bool)
  , rStrike, rDStrike :: !(Maybe Bool)
  , rVanish    :: !(Maybe Bool)
  , rRtl       :: !(Maybe Bool)
  , rUl        :: !(Maybe Text)
  , rUlColor   :: !(Maybe ColorI)
  , rColor     :: !(Maybe ColorI)
  , rHighlight :: !(Maybe ColorI)
  , rShade     :: !(Maybe ColorI)
  , rVert      :: !(Maybe Text)
  , rPos       :: !(Maybe Twip64)
  , rSpacing   :: !(Maybe Twip64)
  , rScale     :: !(Maybe Int)
  , rKern      :: !(Maybe Int)        -- ^ Half-points.
  , rBorder    :: !(Maybe BdrP)
  , rStyle     :: !(Maybe Text)       -- ^ @w:rStyle@ (direct properties only).
  } deriving (Eq, Ord, Show)

emptyRPr :: RPr
emptyRPr = RPr Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing
               Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing
               Nothing Nothing Nothing Nothing Nothing Nothing

-- Right-biased: what the right operand says wins.
instance Semigroup RPr where
  a <> b = RPr
    { rAscii = rAscii b `or'` rAscii a, rHAnsi = rHAnsi b `or'` rHAnsi a
    , rEA = rEA b `or'` rEA a, rCs = rCs b `or'` rCs a
    , rHint = rHint b `or'` rHint a, rSize = rSize b `or'` rSize a
    , rB = rB b `or'` rB a, rI = rI b `or'` rI a
    , rCaps = rCaps b `or'` rCaps a, rSmall = rSmall b `or'` rSmall a
    , rStrike = rStrike b `or'` rStrike a, rDStrike = rDStrike b `or'` rDStrike a
    , rVanish = rVanish b `or'` rVanish a, rRtl = rRtl b `or'` rRtl a
    , rUl = rUl b `or'` rUl a, rUlColor = rUlColor b `or'` rUlColor a
    , rColor = rColor b `or'` rColor a, rHighlight = rHighlight b `or'` rHighlight a
    , rShade = rShade b `or'` rShade a, rVert = rVert b `or'` rVert a
    , rPos = rPos b `or'` rPos a, rSpacing = rSpacing b `or'` rSpacing a
    , rScale = rScale b `or'` rScale a, rKern = rKern b `or'` rKern a
    , rBorder = rBorder b `or'` rBorder a, rStyle = rStyle b `or'` rStyle a }

instance Monoid RPr where
  mempty = emptyRPr

or' :: Maybe a -> Maybe a -> Maybe a
or' (Just x) _ = Just x
or' Nothing y = y
{-# INLINE or' #-}

-- | A border edge as written: style, width in eighths of a point, space in
-- points, colour.
data BdrP = BdrP !Text !Int !Int !ColorI
  deriving (Eq, Ord, Show)

readBdr :: Theme -> Element -> BdrP
readBdr th e =
  BdrP (maybe "none" T.strip (valOf e))
       (fromMaybe 0 (ownAttr "sz" e >>= readInt))
       (fromMaybe 0 (ownAttr "space" e >>= readInt))
       (fromMaybe autoColor (readColorAttrs th ("color", "themeColor", "themeTint", "themeShade") e))

-- | Read a @w:rPr@ (or the @w:rPr@ of a style, a numbering level, a
-- paragraph mark).
readRPr :: Theme -> Element -> RPr
readRPr th e = foldl' step emptyRPr (childElems e)
  where
    step r c
      | elNs c /= NsW = r
      | otherwise = case elLocal c of
          "rFonts" ->
            let slot nm tnm = case ownAttr tnm c of
                  Just t | not (T.null (T.strip t)) -> Just (FrTheme (T.copy (T.strip t)))
                  _ -> case ownAttr nm c of
                    Just n | not (T.null (T.strip n)) -> Just (FrName (T.copy (T.strip n)))
                    _ -> Nothing
            in r { rAscii = slot "ascii" "asciiTheme" `or'` rAscii r
                 , rHAnsi = slot "hAnsi" "hAnsiTheme" `or'` rHAnsi r
                 , rEA = slot "eastAsia" "eastAsiaTheme" `or'` rEA r
                 , rCs = slot "cs" "cstheme" `or'` rCs r
                 , rHint = fmap (T.copy . T.strip) (ownAttr "hint" c) `or'` rHint r }
          "sz" -> r { rSize = fmap (max 2 . min 3276) (valOf c >>= readHalfInt) }
          "b" -> r { rB = Just (tog c) }
          "i" -> r { rI = Just (tog c) }
          "caps" -> r { rCaps = Just (tog c) }
          "smallCaps" -> r { rSmall = Just (tog c) }
          "strike" -> r { rStrike = Just (tog c) }
          "dstrike" -> r { rDStrike = Just (tog c) }
          "vanish" -> r { rVanish = Just (tog c) }
          "rtl" -> r { rRtl = Just (tog c) }
          "u" -> r { rUl = Just (maybe "single" (T.copy . T.strip) (valOf c))
                   , rUlColor = readColorAttrs th ("color", "themeColor", "themeTint", "themeShade") c `or'` rUlColor r }
          "color" -> r { rColor = readColorAttrs th ("val", "themeColor", "themeTint", "themeShade") c `or'` rColor r }
          "highlight" -> r { rHighlight = Just (fromMaybe autoColor (valOf c >>= highlightColor)) }
          "shd" -> r { rShade = Just (readShd th c) }
          "vertAlign" -> r { rVert = fmap (T.copy . T.strip) (valOf c) }
          "position" -> r { rPos = fmap (clampSpacing . halfPtsT) (valOf c >>= readHalfInt) }
          "spacing" -> r { rSpacing = fmap clampSpacing (valOf c >>= readTwips) }
          "w" -> r { rScale = fmap (max 1 . min 600) (valOf c >>= readIntish) }
          "kern" -> r { rKern = fmap (max 0 . min 3276) (valOf c >>= readHalfInt) }
          "bdr" -> r { rBorder = Just (readBdr th c) }
          "rStyle" -> r { rStyle = fmap (T.copy . T.strip) (valOf c) }
          _ -> r
    tog c = readOnOff (valOf c)
    readHalfInt t = case readInt t of
      Just n -> Just n
      Nothing -> fmap (\x -> fromIntegral (x `div` twip64PerHalfPt)) (readHalfPts t)
    readIntish t = readInt (T.dropWhileEnd (== '%') (T.strip t))

clampSpacing :: Twip64 -> Twip64
clampSpacing = max (negate maxRunSpacing) . min maxRunSpacing

-- | Clamp an indent or tab position to ±'maxIndent'.
clampIndent :: Twip64 -> Twip64
clampIndent = max (negate maxIndent) . min maxIndent

------------------------------------------------------------------------------
-- Partial paragraph properties

-- | A tab-stop operation: set a stop (position, @w:val@, @w:leader@), or
-- clear the stop at a position. Applied in cascade order.
data TabOp = TabSet !Twip64 !Text !Text | TabClear !Twip64
  deriving (Eq, Ord, Show)

data PPr = PPr
  { pJc        :: !(Maybe Text)
  , pIndL, pIndR, pIndFirst :: !(Maybe Twip64)
  , pBefore, pAfter :: !(Maybe Twip64)
  , pBeforeAuto, pAfterAuto :: !(Maybe Bool)
  , pLine      :: !(Maybe Int)
  , pLineRule  :: !(Maybe Text)
  , pContextual, pKeepNext, pKeepLines, pWidow, pPageBreak, pSnap, pBidi :: !(Maybe Bool)
  , pTabs      :: ![TabOp]
  , pBdrTop, pBdrLeft, pBdrBottom, pBdrRight, pBdrBetween, pBdrBar :: !(Maybe BdrP)
  , pShade     :: !(Maybe ColorI)
  , pOutline   :: !(Maybe Int)
  , pNumId     :: !(Maybe Int)
  , pIlvl      :: !(Maybe Int)
  , pStyleId   :: !(Maybe Text)   -- ^ @w:pStyle@ (direct properties only).
  , pLinesSpacing :: !Bool        -- ^ @beforeLines@\/@afterLines@\/@firstLineChars@ were given (not modelled).
  , pFrame     :: !Bool           -- ^ @w:framePr@ (not modelled).
  , pMirror    :: !Bool           -- ^ @w:mirrorIndents@ (not modelled).
  } deriving (Eq, Ord, Show)

emptyPPr :: PPr
emptyPPr = PPr Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing
               Nothing Nothing Nothing Nothing Nothing Nothing Nothing [] Nothing Nothing Nothing
               Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing False False False

instance Semigroup PPr where
  a <> b = PPr
    { pJc = pJc b `or'` pJc a
    , pIndL = pIndL b `or'` pIndL a, pIndR = pIndR b `or'` pIndR a
    , pIndFirst = pIndFirst b `or'` pIndFirst a
    , pBefore = pBefore b `or'` pBefore a, pAfter = pAfter b `or'` pAfter a
    , pBeforeAuto = pBeforeAuto b `or'` pBeforeAuto a, pAfterAuto = pAfterAuto b `or'` pAfterAuto a
    , pLine = pLine b `or'` pLine a, pLineRule = pLineRule b `or'` pLineRule a
    , pContextual = pContextual b `or'` pContextual a, pKeepNext = pKeepNext b `or'` pKeepNext a
    , pKeepLines = pKeepLines b `or'` pKeepLines a, pWidow = pWidow b `or'` pWidow a
    , pPageBreak = pPageBreak b `or'` pPageBreak a, pSnap = pSnap b `or'` pSnap a
    , pBidi = pBidi b `or'` pBidi a
    , pTabs = pTabs a ++ pTabs b
    , pBdrTop = pBdrTop b `or'` pBdrTop a, pBdrLeft = pBdrLeft b `or'` pBdrLeft a
    , pBdrBottom = pBdrBottom b `or'` pBdrBottom a, pBdrRight = pBdrRight b `or'` pBdrRight a
    , pBdrBetween = pBdrBetween b `or'` pBdrBetween a, pBdrBar = pBdrBar b `or'` pBdrBar a
    , pShade = pShade b `or'` pShade a, pOutline = pOutline b `or'` pOutline a
    , pNumId = pNumId b `or'` pNumId a, pIlvl = pIlvl b `or'` pIlvl a
    , pStyleId = pStyleId b `or'` pStyleId a
    , pLinesSpacing = pLinesSpacing a || pLinesSpacing b
    , pFrame = pFrame a || pFrame b, pMirror = pMirror a || pMirror b }

instance Monoid PPr where
  mempty = emptyPPr

-- | Tab stops one element may carry (Word allows 64).
maxTabStops :: Int
maxTabStops = 64

-- | Read a @w:pPr@ (direct, of a style, or of a numbering level). Its
-- @w:rPr@ (the paragraph mark), @w:sectPr@ and @w:numPr@'s ids are read by
-- the callers that need them; 'pNumId' and 'pIlvl' are filled in here too.
readPPr :: Theme -> Element -> PPr
readPPr th e = foldl' step emptyPPr (childElems e)
  where
    step p c
      | elNs c /= NsW = p
      | otherwise = case elLocal c of
          "jc" -> p { pJc = fmap (T.copy . T.strip) (valOf c) }
          "ind" ->
            let a n = ownAttr n c >>= readTwips
                firstA = case a "hanging" of
                  Just h -> Just (negate h)
                  Nothing -> a "firstLine"
                chars = any (isJust . flip ownAttr c) ["leftChars", "rightChars", "firstLineChars", "hangingChars", "startChars", "endChars"]
            in p { pIndL = fmap clampIndent (a "left" `or'` a "start") `or'` pIndL p
                 , pIndR = fmap clampIndent (a "right" `or'` a "end") `or'` pIndR p
                 , pIndFirst = fmap clampIndent firstA `or'` pIndFirst p
                 , pLinesSpacing = pLinesSpacing p || chars }
          "spacing" ->
            let a n = ownAttr n c
                tw n = a n >>= readTwips
                lines = any (isJust . a) ["beforeLines", "afterLines"]
            in p { pBefore = fmap (max 0 . min maxIndent) (tw "before") `or'` pBefore p
                 , pAfter = fmap (max 0 . min maxIndent) (tw "after") `or'` pAfter p
                 , pBeforeAuto = fmap (readOnOff . Just) (a "beforeAutospacing") `or'` pBeforeAuto p
                 , pAfterAuto = fmap (readOnOff . Just) (a "afterAutospacing") `or'` pAfterAuto p
                 , pLine = (a "line" >>= readInt) `or'` pLine p
                 , pLineRule = fmap (T.copy . T.strip) (a "lineRule") `or'` pLineRule p
                 , pLinesSpacing = pLinesSpacing p || lines }
          "contextualSpacing" -> p { pContextual = Just (tog c) }
          "keepNext" -> p { pKeepNext = Just (tog c) }
          "keepLines" -> p { pKeepLines = Just (tog c) }
          "widowControl" -> p { pWidow = Just (tog c) }
          "pageBreakBefore" -> p { pPageBreak = Just (tog c) }
          "snapToGrid" -> p { pSnap = Just (tog c) }
          "bidi" -> p { pBidi = Just (tog c) }
          "tabs" -> p { pTabs = pTabs p ++ take maxTabStops (mapMaybe tabOp (children NsW "tab" c)) }
          "pBdr" ->
            let side ns = case mapMaybe (\n -> child NsW n c) ns of
                  (x : _) -> Just (readBdr th x)
                  [] -> Nothing
            in p { pBdrTop = side ["top"] `or'` pBdrTop p
                 , pBdrLeft = side ["left", "start"] `or'` pBdrLeft p
                 , pBdrBottom = side ["bottom"] `or'` pBdrBottom p
                 , pBdrRight = side ["right", "end"] `or'` pBdrRight p
                 , pBdrBetween = side ["between"] `or'` pBdrBetween p
                 , pBdrBar = side ["bar"] `or'` pBdrBar p }
          "shd" -> p { pShade = Just (readShd th c) }
          "outlineLvl" -> p { pOutline = fmap (max 0 . min 9) (valOf c >>= readInt) }
          "numPr" -> p { pNumId = (childVal NsW "numId" c >>= readInt) `or'` pNumId p
                       , pIlvl = fmap (max 0 . min 8) (childVal NsW "ilvl" c >>= readInt) `or'` pIlvl p }
          "pStyle" -> p { pStyleId = fmap (T.copy . T.strip) (valOf c) }
          "framePr" -> p { pFrame = True }
          "mirrorIndents" -> p { pMirror = tog c }
          _ -> p
    tog c = readOnOff (valOf c)
    tabOp t = do
      pos <- ownAttr "pos" t >>= readTwips
      let v = maybe "left" T.strip (valOf t)
          pos' = clampIndent pos
      if v == "clear" then Just (TabClear pos')
        else Just (TabSet pos' (T.copy v) (maybe "none" (T.copy . T.strip) (ownAttr "leader" t)))

------------------------------------------------------------------------------
-- Partial table and cell properties

data TblP = TblP
  { tTop, tLeft, tBottom, tRight, tInsideH, tInsideV :: !(Maybe BdrP)
  , tMarT, tMarL, tMarB, tMarR :: !(Maybe Twip64)
  , tInd       :: !(Maybe Twip64)
  , tJc        :: !(Maybe Text)
  , tSpacing   :: !(Maybe Twip64)
  , tShd       :: !(Maybe ColorI)
  , tLayout    :: !(Maybe Text)
  , tWidth     :: !(Maybe (Text, Text))   -- ^ @w:type@, @w:w@.
  , tRowBand, tColBand :: !(Maybe Int)
  , tLook      :: !(Maybe Int)
      -- ^ @w:tblLook@ as Word's bit mask (0x20 first row, 0x40 last row,
      -- 0x80 first column, 0x100 last column, 0x200 no horizontal banding,
      -- 0x400 no vertical banding).
  , tStyle     :: !(Maybe Text)
  , tFloating  :: !Bool
  } deriving (Eq, Ord, Show)

emptyTblP :: TblP
emptyTblP = TblP Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing
                 Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing False

instance Semigroup TblP where
  a <> b = TblP
    { tTop = tTop b `or'` tTop a, tLeft = tLeft b `or'` tLeft a
    , tBottom = tBottom b `or'` tBottom a, tRight = tRight b `or'` tRight a
    , tInsideH = tInsideH b `or'` tInsideH a, tInsideV = tInsideV b `or'` tInsideV a
    , tMarT = tMarT b `or'` tMarT a, tMarL = tMarL b `or'` tMarL a
    , tMarB = tMarB b `or'` tMarB a, tMarR = tMarR b `or'` tMarR a
    , tInd = tInd b `or'` tInd a, tJc = tJc b `or'` tJc a
    , tSpacing = tSpacing b `or'` tSpacing a, tShd = tShd b `or'` tShd a
    , tLayout = tLayout b `or'` tLayout a, tWidth = tWidth b `or'` tWidth a
    , tRowBand = tRowBand b `or'` tRowBand a, tColBand = tColBand b `or'` tColBand a
    , tLook = tLook b `or'` tLook a, tStyle = tStyle b `or'` tStyle a
    , tFloating = tFloating a || tFloating b }

instance Monoid TblP where
  mempty = emptyTblP

data TcP = TcP
  { cTop, cLeft, cBottom, cRight, cTl2br, cTr2bl :: !(Maybe BdrP)
  , cShd     :: !(Maybe ColorI)
  , cVAlign  :: !(Maybe Text)
  , cMarT, cMarL, cMarB, cMarR :: !(Maybe Twip64)
  , cDir     :: !(Maybe Text)
  , cNoWrap  :: !(Maybe Bool)
  } deriving (Eq, Ord, Show)

emptyTcP :: TcP
emptyTcP = TcP Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing Nothing
               Nothing Nothing Nothing Nothing

instance Semigroup TcP where
  a <> b = TcP
    { cTop = cTop b `or'` cTop a, cLeft = cLeft b `or'` cLeft a
    , cBottom = cBottom b `or'` cBottom a, cRight = cRight b `or'` cRight a
    , cTl2br = cTl2br b `or'` cTl2br a, cTr2bl = cTr2bl b `or'` cTr2bl a
    , cShd = cShd b `or'` cShd a, cVAlign = cVAlign b `or'` cVAlign a
    , cMarT = cMarT b `or'` cMarT a, cMarL = cMarL b `or'` cMarL a
    , cMarB = cMarB b `or'` cMarB a, cMarR = cMarR b `or'` cMarR a
    , cDir = cDir b `or'` cDir a, cNoWrap = cNoWrap b `or'` cNoWrap a }

instance Monoid TcP where
  mempty = emptyTcP

-- Margin widths in @w:tblCellMar@ \/ @w:tcMar@ (dxa only; anything else is
-- ignored).
marW :: Element -> Maybe Twip64
marW m = case ownAttr "type" m of
  Just t | T.strip t `notElem` ["dxa", ""] -> Nothing
  _ -> fmap (max 0 . min maxIndent) (ownAttr "w" m >>= readTwips)

-- | Read a @w:tblPr@.
readTblPr :: Theme -> Element -> TblP
readTblPr th e = foldl' step emptyTblP (childElems e)
  where
    step t c
      | elNs c /= NsW = t
      | otherwise = case elLocal c of
          "tblBorders" ->
            let side ns = case mapMaybe (\n -> child NsW n c) ns of
                  (x : _) -> Just (readBdr th x)
                  [] -> Nothing
            in t { tTop = side ["top"], tLeft = side ["left", "start"], tBottom = side ["bottom"]
                 , tRight = side ["right", "end"], tInsideH = side ["insideH"], tInsideV = side ["insideV"] }
          "tblCellMar" ->
            let m ns = case mapMaybe (\n -> child NsW n c) ns of
                  (x : _) -> marW x
                  [] -> Nothing
            in t { tMarT = m ["top"], tMarL = m ["left", "start"], tMarB = m ["bottom"], tMarR = m ["right", "end"] }
          "tblInd" -> t { tInd = fmap clampIndent (ownAttr "w" c >>= readTwips) }
          "jc" -> t { tJc = fmap (T.copy . T.strip) (valOf c) }
          "tblCellSpacing" -> t { tSpacing = fmap (max 0 . min maxIndent) (ownAttr "w" c >>= readTwips) }
          "shd" -> t { tShd = Just (readShd th c) }
          "tblLayout" -> t { tLayout = fmap (T.copy . T.strip) (ownAttr "type" c) }
          "tblW" -> t { tWidth = Just (maybe "dxa" (T.copy . T.strip) (ownAttr "type" c), maybe "0" (T.copy . T.strip) (ownAttr "w" c)) }
          "tblStyleRowBandSize" -> t { tRowBand = fmap (max 1 . min 100) (valOf c >>= readInt) }
          "tblStyleColBandSize" -> t { tColBand = fmap (max 1 . min 100) (valOf c >>= readInt) }
          "tblLook" -> t { tLook = Just (lookMask c) }
          "tblStyle" -> t { tStyle = fmap (T.copy . T.strip) (valOf c) }
          "tblpPr" -> t { tFloating = True }
          _ -> t
    lookMask c =
      let hexV = case valOf c of
            Just v | T.length (T.strip v) == 4, T.all isHexDigit (T.strip v) ->
              Just (T.foldl' (\a ch -> a * 16 + digitToInt ch) 0 (T.strip v))
            _ -> Nothing
          bit n b = case ownAttr n c of
            Just v -> if readOnOff (Just v) then b else 0
            Nothing -> 0
          hasAttrs = any (isJust . flip ownAttr c) ["firstRow", "lastRow", "firstColumn", "lastColumn", "noHBand", "noVBand"]
      in if hasAttrs
           then bit "firstRow" 0x20 .|. bit "lastRow" 0x40 .|. bit "firstColumn" 0x80
                .|. bit "lastColumn" 0x100 .|. bit "noHBand" 0x200 .|. bit "noVBand" 0x400
           else fromMaybe 0x04A0 hexV

-- | Read a @w:tcPr@ (or a style's @w:tcPr@).
readTcPr :: Theme -> Element -> TcP
readTcPr th e = foldl' step emptyTcP (childElems e)
  where
    step t c
      | elNs c /= NsW = t
      | otherwise = case elLocal c of
          "tcBorders" ->
            let side ns = case mapMaybe (\n -> child NsW n c) ns of
                  (x : _) -> Just (readBdr th x)
                  [] -> Nothing
            in t { cTop = side ["top"], cLeft = side ["left", "start"], cBottom = side ["bottom"]
                 , cRight = side ["right", "end"], cTl2br = side ["tl2br"], cTr2bl = side ["tr2bl"] }
          "shd" -> t { cShd = Just (readShd th c) }
          "vAlign" -> t { cVAlign = fmap (T.copy . T.strip) (valOf c) }
          "tcMar" ->
            let m ns = case mapMaybe (\n -> child NsW n c) ns of
                  (x : _) -> marW x
                  [] -> Nothing
            in t { cMarT = m ["top"], cMarL = m ["left", "start"], cMarB = m ["bottom"], cMarR = m ["right", "end"] }
          "textDirection" -> t { cDir = fmap (T.copy . T.strip) (valOf c) }
          "noWrap" -> t { cNoWrap = Just (readOnOff (valOf c)) }
          _ -> t

-- | One conditional format of a table style (@w:tblStylePr@).
data CondP = CondP
  { cpP :: !PPr
  , cpR :: !RPr
  , cpT :: !TblP
  , cpC :: !TcP
  } deriving (Eq, Ord, Show)

instance Semigroup CondP where
  CondP a b c d <> CondP a' b' c' d' = CondP (a <> a') (b <> b') (c <> c') (d <> d')

instance Monoid CondP where
  mempty = CondP emptyPPr emptyRPr emptyTblP emptyTcP

------------------------------------------------------------------------------
-- Styles

data StyleDef = StyleDef
  { sdId      :: !Text
  , sdType    :: !Text            -- ^ @paragraph@, @character@, @table@, @numbering@.
  , sdBasedOn :: !(Maybe Text)
  , sdDefault :: !Bool
  , sdP       :: !PPr
  , sdR       :: !RPr
  , sdT       :: !TblP
  , sdC       :: !TcP
  , sdConds   :: !(M.Map Text CondP)
  } deriving (Eq, Show)

-- | A style with its @basedOn@ chain merged in.
data EffStyle = EffStyle
  { esP     :: !PPr
  , esR     :: !RPr
  , esT     :: !TblP
  , esC     :: !TcP
  , esConds :: !(M.Map Text CondP)
  , esDepthCut :: !Bool   -- ^ The chain was cut (a cycle or 'maxStyleDepth').
  } deriving (Eq, Show)

emptyEff :: EffStyle
emptyEff = EffStyle emptyPPr emptyRPr emptyTblP emptyTcP M.empty False

data Styles = Styles
  { stDefs       :: !(M.Map Text StyleDef)
  , stEff        :: ML.Map Text EffStyle      -- ^ Lazy: each chain merged on first use.
  , stDefRPr     :: !RPr                      -- ^ @w:docDefaults\/w:rPrDefault@.
  , stDefPPr     :: !PPr
  , stDefaultPar :: !(Maybe Text)
  , stDefaultChar :: !(Maybe Text)
  , stDefaultTbl :: !(Maybe Text)
  , stDefaultNum :: !(Maybe Text)
  , stCut        :: !Bool                     -- ^ Some chain was cut.
  }

emptyStyles :: Styles
emptyStyles = Styles M.empty ML.empty emptyRPr emptyPPr Nothing Nothing Nothing Nothing False

-- | Styles one part may define (a real one has a few hundred).
maxStyles :: Int
maxStyles = 8192

-- | Read @w:styles@ with the theme for its colours.
parseStyles :: Theme -> Element -> Styles
parseStyles th root =
  let dd = child NsW "docDefaults" root
      defR = maybe emptyRPr (readRPr th) (dd >>= child NsW "rPrDefault" >>= child NsW "rPr")
      defP = maybe emptyPPr (readPPr th) (dd >>= child NsW "pPrDefault" >>= child NsW "pPr")
      defs = mapMaybe style (take maxStyles (children NsW "style" root))
      dmap = M.fromListWith (\_ old -> old) [ (sdId d, d) | d <- defs ]
      dflt ty = case [ sdId d | d <- defs, sdType d == ty, sdDefault d ] of
        (i : _) -> Just i
        [] -> Nothing
      eff = ML.mapWithKey (\k _ -> mergeChain dmap k) dmap
  in Styles dmap eff defR defP (dflt "paragraph") (dflt "character") (dflt "table") (dflt "numbering")
            (any esDepthCut (ML.elems eff))
  where
    style s = do
      sid <- attr NsW "styleId" s
      let ty = maybe "paragraph" T.strip (ownAttr "type" s)
          conds = M.fromListWith (\new old -> old <> new)
            [ (T.copy (T.strip ct), cond c)
            | c <- children NsW "tblStylePr" s, Just ct <- [ownAttr "type" c] ]
      Just StyleDef
        { sdId = T.copy (T.strip sid), sdType = T.copy ty
        , sdBasedOn = fmap (T.copy . T.strip) (childVal NsW "basedOn" s)
        , sdDefault = maybe False (readOnOff . Just) (ownAttr "default" s)
        , sdP = maybe emptyPPr (readPPr th) (child NsW "pPr" s)
        , sdR = maybe emptyRPr (readRPr th) (child NsW "rPr" s)
        , sdT = maybe emptyTblP (readTblPr th) (child NsW "tblPr" s)
        , sdC = maybe emptyTcP (readTcPr th) (child NsW "tcPr" s)
        , sdConds = conds }
    cond c = CondP (maybe emptyPPr (readPPr th) (child NsW "pPr" c))
                   (maybe emptyRPr (readRPr th) (child NsW "rPr" c))
                   (maybe emptyTblP (readTblPr th) (child NsW "tblPr" c))
                   (maybe emptyTcP (readTcPr th) (child NsW "tcPr" c))

-- The chain from the root ancestor down to the style, cycle-safe, bounded,
-- and staying within one style type.
mergeChain :: M.Map Text StyleDef -> Text -> EffStyle
mergeChain dmap k = case M.lookup k dmap of
  Nothing -> emptyEff
  Just d0 ->
    let go :: S.Set Text -> Int -> StyleDef -> ([StyleDef], Bool)
        go seen n d = case sdBasedOn d of
          Nothing -> ([d], False)
          Just p
            | n >= maxStyleDepth -> ([d], True)
            | S.member p seen -> ([d], True)
            | otherwise -> case M.lookup p dmap of
                Just pd | sdType pd == sdType d ->
                  let (up, cut) = go (S.insert p seen) (n + 1) pd in (d : up, cut)
                _ -> ([d], False)
        (chainUp, cut) = go (S.singleton k) 1 d0
        chain = reverse chainUp
    in EffStyle
         { esP = foldMap sdP chain, esR = foldMap sdR chain
         , esT = foldMap sdT chain, esC = foldMap sdC chain
         , esConds = foldl' (M.unionWith (flip (<>))) M.empty (map sdConds chain)
         , esDepthCut = cut }

-- | A style's definition by id.
styleOf :: Styles -> Text -> Maybe StyleDef
styleOf st k = M.lookup k (stDefs st)

-- | A style with its chain merged ('emptyEff' for an unknown id).
effStyle :: Styles -> Text -> EffStyle
effStyle st k = ML.findWithDefault emptyEff k (stEff st)

------------------------------------------------------------------------------
-- Finalising

-- | The four slots of a merged partial as family names, never empty: a
-- slot left unset falls back to the ASCII font, and the ASCII font to the
-- high-ANSI one and finally to Times New Roman.
finalFonts :: ThemeInfo -> RPr -> (Text, Text, Text, Text, FontHint)
finalFonts ti r =
  let name ref = case ref of
        Just (FrName n) -> n
        Just (FrTheme t) -> themeFontName ti t
        Nothing -> T.empty
      a0 = name (rAscii r); h0 = name (rHAnsi r); e0 = name (rEA r); c0 = name (rCs r)
      firstNE = foldr (\x y -> if T.null x then y else x) "Times New Roman"
      a = firstNE [a0, h0]
      h = firstNE [h0, a]
      e = firstNE [e0, a]
      c = firstNE [c0, a]
      hint = case rHint r of
        Just "eastAsia" -> HintEastAsia
        Just "cs" -> HintCs
        _ -> HintDefault
  in (a, h, e, c, hint)

-- | A merged partial as resolved run properties (fonts not interned; the
-- caller interns).
finalRun :: ThemeInfo -> RPr -> RunProps
finalRun ti r =
  let (a, h, e, c, hint) = finalFonts ti r
      ul = case rUl r of
        Nothing -> UlNone
        Just v -> case v of
          "single" -> UlSingle; "words" -> UlWords; "double" -> UlDouble; "thick" -> UlThick
          "dotted" -> UlDotted; "dottedHeavy" -> UlDotted; "dash" -> UlDash; "dashedHeavy" -> UlDash
          "dashLong" -> UlDash; "dashLongHeavy" -> UlDash; "dotDash" -> UlDotDash
          "dashDotHeavy" -> UlDotDash; "dotDotDash" -> UlDotDotDash; "dashDotDotHeavy" -> UlDotDotDash
          "wave" -> UlWave; "wavyHeavy" -> UlWave; "wavyDouble" -> UlWave
          "none" -> UlNone
          _ -> UlSingle
      col m = m >>= unpackColor
  in RunProps
       { rpFonts = RunFonts a h e c hint
       , rpSizeHp = fromMaybe 20 (rSize r)
       , rpBold = fromMaybe False (rB r)
       , rpItalic = fromMaybe False (rI r)
       , rpUnderline = ul
       , rpUlColor = if ul == UlNone then Nothing else col (rUlColor r)
       , rpStrike = if fromMaybe False (rDStrike r) then StrikeDouble
                    else if fromMaybe False (rStrike r) then StrikeSingle else StrikeNone
       , rpColor = col (rColor r)
       , rpHighlight = col (rHighlight r)
       , rpShade = col (rShade r)
       , rpVertAlign = case rVert r of
           Just "superscript" -> VertSuper
           Just "subscript" -> VertSub
           _ -> VertBaseline
       , rpPosition = fromMaybe 0 (rPos r)
       , rpCaps = if fromMaybe False (rCaps r) then CapsAll
                  else if fromMaybe False (rSmall r) then CapsSmall else CapsNone
       , rpSpacing = fromMaybe 0 (rSpacing r)
       , rpScale = fromMaybe 100 (rScale r)
       , rpKernHp = fromMaybe 0 (rKern r)
       , rpBorder = maybe noBorder finalBorder (rBorder r)
       , rpRtl = fromMaybe False (rRtl r) }

-- | A border as written to the model's edge: @nil@\/@none@ draw nothing,
-- the art and compound styles draw as 'BsOther' (single), a visible
-- border's width is clamped to Word's 1\/4–6 pt and its space to 0–31 pt,
-- and \"auto\" is black.
finalBorder :: BdrP -> Border
finalBorder (BdrP sty sz sp col) =
  let s = case sty of
        "nil" -> BsNone; "none" -> BsNone; "" -> BsNone
        "single" -> BsSingle; "thick" -> BsThick; "double" -> BsDouble; "triple" -> BsTriple
        "dotted" -> BsDotted; "dashed" -> BsDashed; "dashSmallGap" -> BsDashed
        "dotDash" -> BsDotDash; "dotDotDash" -> BsDotDotDash
        "wave" -> BsWave; "doubleWave" -> BsWave
        _ -> BsOther
  in if s == BsNone then noBorder
     else Border s (eighthPtsT (max 2 (min 48 sz))) (ptsT (max 0 (min 31 sp)))
                 (fromMaybe (Color 0 0 0 1) (unpackColor col))

-- | A merged paragraph partial as resolved properties ('ppStyle' 0; the
-- caller sets it and interns the result).
finalPar :: PPr -> ParProps
finalPar p =
  let align = case pJc p of
        Just v -> case v of
          "center" -> AlCenter; "right" -> AlRight; "end" -> AlRight
          "both" -> AlBoth; "justify" -> AlBoth
          "distribute" -> AlDistribute; "thaiDistribute" -> AlDistribute
          "lowKashida" -> AlBoth; "mediumKashida" -> AlBoth; "highKashida" -> AlBoth
          _ -> AlLeft
        Nothing -> AlLeft
      auto14 = 14 * twip64PerPt
      before = if fromMaybe False (pBeforeAuto p) then auto14 else fromMaybe 0 (pBefore p)
      after = if fromMaybe False (pAfterAuto p) then auto14 else fromMaybe 0 (pAfter p)
      line = case (fromMaybe "auto" (pLineRule p), pLine p) of
        (_, Nothing) -> LineAuto 240
        ("exact", Just n) -> LineExact (twipsT (abs n))
        ("atLeast", Just n) -> LineAtLeast (twipsT (abs n))
        (_, Just n) | n < 0 -> LineExact (twipsT (abs n))
                    | otherwise -> LineAuto (max 1 (min 31680 n))
      tabs = M.elems (foldl' tabStep M.empty (pTabs p))
      tabStep m op = case op of
        TabClear pos -> M.delete pos m
        TabSet pos k l -> case tabKind k of
          Nothing -> M.delete pos m
          Just kind -> M.insert pos (TabStop pos kind (leader l)) m
      tabKind k = case k of
        "left" -> Just TabLeft; "start" -> Just TabLeft; "num" -> Just TabLeft
        "center" -> Just TabCenter; "right" -> Just TabRight; "end" -> Just TabRight
        "decimal" -> Just TabDecimal; "bar" -> Just TabBar
        "clear" -> Nothing
        _ -> Just TabLeft
      leader l = case l of
        "dot" -> LeaderDot; "hyphen" -> LeaderHyphen; "underscore" -> LeaderUnderscore
        "heavy" -> LeaderUnderscore; "middleDot" -> LeaderMiddleDot
        _ -> LeaderNone
      bd = maybe noBorder finalBorder
  in ParProps
       { ppAlign = align
       , ppIndLeft = fromMaybe 0 (pIndL p)
       , ppIndRight = fromMaybe 0 (pIndR p)
       , ppIndFirst = fromMaybe 0 (pIndFirst p)
       , ppSpaceBefore = before
       , ppSpaceAfter = after
       , ppLine = line
       , ppContextual = fromMaybe False (pContextual p)
       , ppKeepNext = fromMaybe False (pKeepNext p)
       , ppKeepLines = fromMaybe False (pKeepLines p)
       , ppWidowControl = fromMaybe True (pWidow p)
       , ppPageBreakBefore = fromMaybe False (pPageBreak p)
       , ppTabs = take maxTabStops (sortOn tsPos tabs)
       , ppBorders = ParBorders (bd (pBdrTop p)) (bd (pBdrLeft p)) (bd (pBdrBottom p))
                                (bd (pBdrRight p)) (bd (pBdrBetween p)) (bd (pBdrBar p))
       , ppShade = pShade p >>= unpackColor
       , ppStyle = 0
       , ppOutlineLvl = case pOutline p of
           Just n | n <= 8 -> n
           _ -> -1
       , ppSnapToGrid = fromMaybe True (pSnap p)
       , ppRtl = fromMaybe False (pBidi p) }
