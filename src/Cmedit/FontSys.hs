{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | System font substitution: which installed font files should stand in
-- for a font a document names but does not embed (PDF's standard 14 and
-- every unembedded TrueType, SVG/CSS @font-family@ lists).
--
-- Pure by design: the driver lists the font directories ('fontDirectories'
-- says where) and hands over the file paths; this module only ranks them.
-- Decisions that carry weight:
--
-- * __Matching is by well-known file names, not by opening fonts.__ Reading
--   the @name@ table of several hundred files to answer one request would
--   cost more than rendering the page; the substitutes that matter ship
--   under stable names on every platform (URW base35 / Nimbus, Liberation,
--   DejaVu, Noto, FreeFont, and the Windows/macOS core fonts), so a table
--   of names is both cheaper and more predictable.
--
-- * __Metric compatibility first, design second, coverage last.__ For the
--   PostScript core fonts the URW clones are the same designs at the same
--   widths; Liberation is metric-compatible with Arial/Times/Courier New;
--   DejaVu, Noto and FreeFont are fallbacks that at least cover the
--   characters. The PDF renderer stretches a substitute's advances to the
--   document's widths anyway, so a metric-compatible face is what makes
--   the result look /right/, not merely legible.
--
-- * __Any family is also tried literally__ ("Noto Serif Display" bold →
--   @NotoSerifDisplay-Bold.ttf@) by normalising both sides to lower-case
--   alphanumerics, so families outside the tables still resolve when they
--   are installed.
--
-- * __The design is honoured before the style.__ Candidates are ranked:
--   the faithful substitutes in the exact style, then the faithful
--   substitutes in the other styles (nearest first), and only then the
--   generic fallbacks. So Helvetica-Bold prefers Liberation Sans Bold to
--   NimbusSans-Regular (both are Helvetica-shaped, one has the weight),
--   but on a machine with only NimbusSans-Regular it still gets that
--   rather than DejaVu Sans Bold: the caller can embolden a regular face,
--   it cannot redraw the wrong one.
--
-- * __Three request kinds a document needs that no metric clone serves__
--   (plan 0043): 'ClsMath' (Cambria Math → the OpenType math faces),
--   'ClsWingdings' (Wingdings, Wingdings 2\/3, Webdings → the real file,
--   else faces that draw the /Unicode/ characters 'puaToUnicode' maps their
--   codes to), and 'ClsCJKSans'\/'ClsCJKSerif' (MS Gothic, SimSun, Malgun
--   Gothic, 游明朝 … → Noto\/Source Han CJK, then the region's own system
--   fonts, then every other CJK face). Family names written in full-width
--   forms (Word's @ＭＳ 明朝@) are folded to ASCII before classification.
module Cmedit.FontSys
  ( FontRequest(..)
  , fontRequest
  , OS(..)
  , substituteFor
  , fontDirectories
  , fontEnvVars
  , parseFamilyName
  , FontClass(..)
  , classifyFamily
  , substituteForClass
    -- * Symbol fonts: private-use codes to Unicode
  , SymbolFont(..)
  , symbolFontOf
  , puaToUnicode
  , puaToUnicodeFor
  , puaCandidates
  ) where

import Data.Char (isAlphaNum, toLower, isUpper, chr, ord)
import qualified Data.IntMap.Strict as IM
import Data.List (isPrefixOf, isSuffixOf, isInfixOf, nub, sortOn, stripPrefix)
import qualified Data.Map.Strict as M
import Data.Maybe (fromMaybe, mapMaybe)
import Data.Text (Text)
import qualified Data.Text as T

-- | What a document asks for. The flags come from wherever the caller has
-- them (a PDF @/FontDescriptor@'s @/Flags@, CSS @font-weight@/@font-style@)
-- and are OR-ed with what the family name itself says ("-BoldOblique").
data FontRequest = FontRequest
  { frFamily   :: !Text   -- ^ As written: "Helvetica-BoldOblique", "ArialMT", "sans-serif", "ABCDEF+Calibri".
  , frBold     :: !Bool
  , frItalic   :: !Bool
  , frMono     :: !Bool   -- ^ Fixed pitch (PDF flag 1).
  , frSerif    :: !Bool   -- ^ Serif (PDF flag 2).
  , frSymbolic :: !Bool   -- ^ Symbolic (PDF flag 3): a non-Latin glyph set.
  } deriving (Eq, Show)

-- | A request with no flags set.
fontRequest :: Text -> FontRequest
fontRequest fam = FontRequest fam False False False False False

data OS = OSLinux | OSMac | OSWindows deriving (Eq, Show)

-- | Where fonts live, for the environment (the driver passes the variables it
-- read; this module stays pure) and a home directory. The driver lists these
-- recursively; a missing directory is simply empty. Windows is located through
-- @%WINDIR%@ (or @%SystemRoot%@; Windows need not live on @C:@) and the
-- per-user fonts through @%LOCALAPPDATA%@ (redirectable, so not assumed to be
-- under the profile), falling back to the defaults when unset.
fontDirectories :: OS -> [(String, String)] -> FilePath -> [FilePath]
fontDirectories os env home = case os of
  OSLinux -> [ "/usr/share/fonts", "/usr/local/share/fonts", home ++ "/.local/share/fonts"
             , home ++ "/.fonts", "/usr/share/X11/fonts/Type1", "/usr/X11R6/lib/X11/fonts" ]
  OSMac -> [ "/System/Library/Fonts", "/System/Library/Fonts/Supplemental", "/Library/Fonts"
           , home ++ "/Library/Fonts" ]
  OSWindows -> [ winDir ++ "\\Fonts", localData ++ "\\Microsoft\\Windows\\Fonts" ]
  where
    var k = case lookup k env of
      Just v | not (null v) -> Just (trimSep v)
      _ -> Nothing
    trimSep = reverse . dropWhile (`elem` ("\\/" :: String)) . reverse
    winDir = fromMaybe "C:\\Windows" (maybe (var "SystemRoot") Just (var "WINDIR"))
    localData = fromMaybe (home ++ "\\AppData\\Local") (var "LOCALAPPDATA")

-- | The environment variables 'fontDirectories' reads.
fontEnvVars :: [String]
fontEnvVars = ["WINDIR", "SystemRoot", "LOCALAPPDATA"]

------------------------------------------------------------------------------
-- Families

-- | What a family name is a request /for/, once the vendor spellings are
-- folded together.
data FontClass
  = ClsHelvetica | ClsHelveticaNarrow | ClsArial | ClsTimes | ClsTimesNewRoman
  | ClsCourier | ClsCourierNew | ClsSymbol | ClsDingbats
  | ClsBookman | ClsAvantGarde | ClsPalatino | ClsNewCentury | ClsZapfChancery
  | ClsCalibri | ClsCambria | ClsGeorgia | ClsVerdana | ClsTahoma | ClsSegoe
  | ClsGaramond | ClsConsolas
  | ClsMath        -- ^ Cambria Math and the OpenType math faces.
  | ClsWingdings   -- ^ Wingdings, Wingdings 2 and 3, Webdings.
  | ClsCJKSans     -- ^ A Chinese, Japanese or Korean gothic\/hei\/dotum face.
  | ClsCJKSerif    -- ^ A CJK mincho\/song\/ming\/batang face.
  | ClsSans | ClsSerif | ClsMono | ClsCursive | ClsFantasy
  | ClsOther
  deriving (Eq, Ord, Show)

-- | Split a family name as written into its base family and the style the
-- name itself carries: @"ABCDEF+TimesNewRomanPS-BoldItalicMT"@ →
-- @("timesnewroman", bold, italic)@. The base is normalised (lower-case,
-- alphanumerics only, the PostScript @MT@/@PS@/@PSMT@ vendor suffixes and
-- a subset tag removed).
parseFamilyName :: Text -> (String, Bool, Bool)
parseFamilyName t0 = (base, bold, italic)
  where
    raw = map foldWidth (T.unpack (dropSubset (T.strip t0)))
    -- Full-width ASCII (U+FF01..FF5E) and the ideographic space: Word
    -- writes Japanese family names as "ＭＳ 明朝".
    foldWidth c
      | c >= '\xFF01' && c <= '\xFF5E' = chr (ord c - 0xFEE0)
      | c == '\x3000' = ' '
      | otherwise = c
    dropSubset t = case T.breakOn "+" t of
      (pre, rest) | T.length pre == 6, T.all isUpper pre, not (T.null rest) -> T.drop 1 rest
      _ -> t
    low = map toLower raw
    -- The family part ends at the first '-' or ',' (PostScript and PDF
    -- style separators); spaces join words of a CSS name.
    (famPart, stylePart) = break (`elem` ['-', ',']) low
    norm = filter isAlphaNum
    styleWords = norm stylePart
    famN0 = norm famPart
    -- Style may also be glued on ("ArialBold", "Arial Bold", "TimesItalic").
    (famN1, glued) = stripStyleSuffix famN0
    famN = stripVendor famN1
    allStyle = styleWords ++ glued
    bold = any (`isInfixOf` allStyle) ["bold", "black", "heavy", "semibold", "demibold", "demi"]
           || any (`isSuffixOf` allStyle) ["bd", "bdit", "bdita"]
    italic = any (`isInfixOf` allStyle) ["italic", "oblique", "ital", "slanted", "kursiv"]
             || any (`isSuffixOf` allStyle) ["it", "bdit", "bdita"]
    base = famN

stripVendor :: String -> String
stripVendor s = fromMaybe s (firstJust [ stripSuffix v s | v <- ["psmt", "mt", "ps"], length s > length v + 3 ])
  where stripSuffix suf x = if suf `isSuffixOf` x then Just (take (length x - length suf) x) else Nothing

stripStyleSuffix :: String -> (String, String)
stripStyleSuffix s = go s ""
  where
    -- Only words no family name ends in: "Nimbus Roman" and "URW Gothic
    -- Book" must keep their last word.
    sufs = ["bolditalic", "boldoblique", "bold", "italic", "oblique", "regular", "demi", "black"]
    go x acc = case firstJust [ fmap (\b -> (b, suf)) (stripSuf suf x) | suf <- sufs, length x > length suf + 2 ] of
      Just (b, suf) -> go b (suf ++ acc)
      Nothing -> (x, acc)
    stripSuf suf x = if suf `isSuffixOf` x then Just (take (length x - length suf) x) else Nothing

firstJust :: [Maybe a] -> Maybe a
firstJust (Just x : _) = Just x
firstJust (_ : xs) = firstJust xs
firstJust [] = Nothing

-- | The class a normalised family belongs to.
classifyFamily :: String -> FontClass
classifyFamily f
  | f `elem` ["helveticanarrow", "arialnarrow", "nimbussansnarrow", "liberationsansnarrow"] = ClsHelveticaNarrow
  | "helvetica" `isPrefixOf` f || f `elem` ["nimbussans", "nimbussansl", "texgyreheros", "freesans", "n019003l"] = ClsHelvetica
  | f `elem` ["arial", "liberationsans", "arimo", "arialunicode"] = ClsArial
  | f `elem` ["times", "timesroman", "nimbusroman", "nimbusromanno9l", "texgyretermes", "freeserif"] = ClsTimes
  | "timesnewroman" `isPrefixOf` f || f `elem` ["liberationserif", "tinos", "tnr"] = ClsTimesNewRoman
  | f `elem` ["courier", "nimbusmonops", "nimbusmono", "nimbusmonol", "texgyrecursor", "freemono"] = ClsCourier
  | "couriernew" `isPrefixOf` f || f `elem` ["liberationmono", "cousine"] = ClsCourierNew
  | f `elem` ["symbol", "standardsymbolsps", "standardsyml", "symbolmt"] = ClsSymbol
  | "zapfdingbats" `isPrefixOf` f || f `elem` ["dingbats", "itczapfdingbats", "d050000l"] = ClsDingbats
  | "bookman" `isPrefixOf` f || "itcbookman" `isPrefixOf` f || f == "urwbookman" || f == "urwbookmanl" = ClsBookman
  | "avantgarde" `isPrefixOf` f || "itcavantgarde" `isPrefixOf` f || f == "urwgothic" || f == "urwgothicl" = ClsAvantGarde
  | "palatino" `isPrefixOf` f || f `elem` ["p052", "urwpalladio", "urwpalladiol", "bookantiqua", "texgyrepagella"] = ClsPalatino
  | "newcentury" `isPrefixOf` f || "centuryschoolbook" `isPrefixOf` f || f `elem` ["c059", "centuryschl", "texgyreschola"] = ClsNewCentury
  | "zapfchancery" `isPrefixOf` f || "itczapfchancery" `isPrefixOf` f || f `elem` ["z003", "urwchanceryl"] = ClsZapfChancery
  | f `elem` ["calibri", "carlito"] = ClsCalibri
  | f `elem` mathFamilies = ClsMath
  | f `elem` ["cambria", "caladea"] = ClsCambria
  | f `elem` ["georgia", "gelasio"] = ClsGeorgia
  | f `elem` ["verdana"] = ClsVerdana
  | f `elem` ["tahoma"] = ClsTahoma
  | "segoeui" `isPrefixOf` f = ClsSegoe
  | "garamond" `isPrefixOf` f || "ebgaramond" `isPrefixOf` f || "adobegaramond" `isPrefixOf` f = ClsGaramond
  | f `elem` ["consolas", "inconsolata", "menlo", "monaco", "lucidaconsole"] = ClsConsolas
  | f `elem` ["wingdings", "wingdings2", "wingdings3", "webdings"] = ClsWingdings
  | Just (serif, _) <- cjkFamily f = if serif then ClsCJKSerif else ClsCJKSans
  | f `elem` ["sansserif", "sans", "systemui", "uisansserif", "helveticaneue", "lucidagrande", "lucidasans"] = ClsSans
  | f `elem` ["serif", "uiserif"] = ClsSerif
  | f `elem` ["monospace", "mono", "uimonospace"] = ClsMono
  | f `elem` ["cursive", "comicsansms"] = ClsCursive
  | f `elem` ["fantasy", "impact"] = ClsFantasy
  | otherwise = ClsOther

-- | Math families (normalised). Cambria Math was 'ClsCambria' before
-- plan 0043; the math faces are what an equation needs.
mathFamilies :: [String]
mathFamilies =
  [ "cambriamath", "stixtwomath", "stix2math", "stixmath", "latinmodernmath"
  , "dejavumathtexgyre", "texgyredejavumath", "notosansmath", "texgyretermesmath"
  , "texgyrepagellamath", "texgyrebonummath", "texgyrescholamath", "libertinusmath"
  , "xitsmath", "asanamath", "firamath" ]

-- | Where a CJK family is from, which decides which system fonts are its
-- closest substitutes (a Korean face lacks most Han characters a Chinese
-- document needs, and the regional glyph forms differ).
data Region = RJp | RSc | RTc | RKr | RAny deriving (Eq, Show)

-- | A CJK family (normalised, full-width folded): whether it is a serif
-- (mincho\/song\/ming\/batang) design, and its region. Exact names first,
-- then prefixes (vendor families come in many weights and regions).
cjkFamily :: String -> Maybe (Bool, Region)
cjkFamily f = case lookup f exact of
  Just r -> Just r
  Nothing -> firstJust [ Just r | (p, r) <- prefixes, p `isPrefixOf` f ]
  where
    sans r ns = [ (n, (False, r)) | n <- ns ]
    serif r ns = [ (n, (True, r)) | n <- ns ]
    exact =
      sans RJp ["msgothic", "mspgothic", "msuigothic", "meiryo", "meiryoui", "yugothic", "yugothicui"
               , "yugothicmedium", "yugothiclight", "ipagothic", "ipapgothic", "ipaexgothic", "takaogothic"
               , "takaopgothic", "notosansjp", "msゴシック", "mspゴシック", "游ゴシック", "メイリオ"]
      ++ serif RJp ["msmincho", "mspmincho", "yumincho", "yuminchodemibold", "ipamincho", "ipapmincho", "ipaexmincho"
                   , "takaomincho", "takaopmincho", "notoserifjp", "hanamina", "hanaminb"
                   , "ms明朝", "msp明朝", "游明朝"]
      ++ sans RSc ["simhei", "notosanssc", "wenquanyizenhei", "wenquanyimicrohei", "wqyzenhei", "wqymicrohei"
                  , "黑体", "微软雅黑", "等线", "华文黑体"]
      ++ serif RSc ["simsun", "nsimsun", "simsunextb", "kaiti", "kaitigb2312", "fangsong", "fangsonggb2312"
                   , "stsong", "stkaiti", "stfangsong", "notoserifsc", "arplumingcn", "arplukaicn"
                   , "宋体", "新宋体", "楷体", "仿宋", "华文宋体", "华文楷体"]
      ++ sans RTc ["notosanstc", "notosanshk", "微軟正黑體"]
      ++ serif RTc ["dfkaisb", "notoseriftc", "notoserifhk", "arplumingtw", "arplukaitw"
                   , "新細明體", "細明體", "標楷體"]
      ++ sans RKr ["malgungothic", "gulim", "gulimche", "dotum", "dotumche", "applesdgothicneo", "undotum"
                  , "notosanskr", "맑은고딕", "굴림", "굴림체", "돋움", "돋움체"]
      ++ serif RKr ["batang", "batangche", "gungsuh", "gungsuhche", "applemyungjo", "unbatang", "notoserifkr"
                   , "바탕", "바탕체", "궁서", "궁서체"]
    prefixes =
      [ ("notosanscjkjp", (False, RJp)), ("notosanscjksc", (False, RSc)), ("notosanscjktc", (False, RTc))
      , ("notosanscjkhk", (False, RTc)), ("notosanscjkkr", (False, RKr)), ("notosansmonocjk", (False, RAny))
      , ("notosanscjk", (False, RAny))
      , ("notoserifcjkjp", (True, RJp)), ("notoserifcjksc", (True, RSc)), ("notoserifcjktc", (True, RTc))
      , ("notoserifcjkhk", (True, RTc)), ("notoserifcjkkr", (True, RKr)), ("notoserifcjk", (True, RAny))
      , ("sourcehansansjp", (False, RJp)), ("sourcehansanssc", (False, RSc)), ("sourcehansanstc", (False, RTc))
      , ("sourcehansanskr", (False, RKr)), ("sourcehansans", (False, RAny))
      , ("sourcehanserifjp", (True, RJp)), ("sourcehanserifsc", (True, RSc)), ("sourcehanseriftc", (True, RTc))
      , ("sourcehanserifkr", (True, RKr)), ("sourcehanserif", (True, RAny))
      , ("hiraginomincho", (True, RJp)), ("hiraginokakugothic", (False, RJp)), ("hiraginosansgb", (False, RSc))
      , ("hiraginosans", (False, RJp)), ("ヒラギノ明朝", (True, RJp)), ("ヒラギノ角ゴ", (False, RJp))
      , ("microsoftyahei", (False, RSc)), ("dengxian", (False, RSc)), ("pingfangsc", (False, RSc))
      , ("pingfangtc", (False, RTc)), ("pingfanghk", (False, RTc)), ("pingfang", (False, RSc))
      , ("stheiti", (False, RSc)), ("heiti", (False, RSc)), ("songti", (True, RSc))
      , ("microsoftjhenghei", (False, RTc)), ("pmingliu", (True, RTc)), ("mingliu", (True, RTc))
      , ("nanumgothic", (False, RKr)), ("nanumbarungothic", (False, RKr)), ("nanummyeongjo", (True, RKr))
      , ("droidsansfallback", (False, RAny)) ]

------------------------------------------------------------------------------
-- Candidate tables

-- | Style index: 0 regular, 1 bold, 2 italic, 3 bold italic.
type Style = Int

-- | A file family: the normalised file-name stems of its four styles, in
-- 'Style' order. Several stems per style cover the vendor spellings.
data Fam = Fam [String] [String] [String] [String]

stems :: Style -> Fam -> [String]
stems s (Fam r b i bi) = case s of
  0 -> r; 1 -> b; 2 -> i; _ -> bi

-- Four standard style suffixes on a stem, the common naming scheme.
std :: String -> Fam
std n = Fam [n ++ "regular", n, n ++ "roman", n ++ "book"] [n ++ "bold"]
            [n ++ "italic", n ++ "oblique"] [n ++ "bolditalic", n ++ "boldoblique"]

-- The URW base35 names, new (2017+) and old (gsfonts) spellings.
nimbusSans, nimbusSansNarrow, nimbusRoman, nimbusMono, urwBookman, urwGothic, p052, c059, z003 :: Fam
nimbusSans = Fam ["nimbussansregular", "nimbussanslregu", "n019003l"] ["nimbussansbold", "nimbussanslbold", "n019004l"]
                 ["nimbussansitalic", "nimbussansoblique", "nimbussanslreguital", "n019023l"]
                 ["nimbussansbolditalic", "nimbussansboldoblique", "nimbussanslboldital", "n019024l"]
nimbusSansNarrow = Fam ["nimbussansnarrowregular", "n019043l"] ["nimbussansnarrowbold", "n019044l"]
                       ["nimbussansnarrowoblique", "nimbussansnarrowitalic", "n019063l"]
                       ["nimbussansnarrowboldoblique", "nimbussansnarrowbolditalic", "n019064l"]
nimbusRoman = Fam ["nimbusromanregular", "nimbusromno9lregu", "n021003l"] ["nimbusromanbold", "nimbusromno9lmedi", "n021004l"]
                  ["nimbusromanitalic", "nimbusromno9lreguital", "n021023l"]
                  ["nimbusromanbolditalic", "nimbusromno9lmediital", "n021024l"]
nimbusMono = Fam ["nimbusmonopsregular", "nimbusmonolregu", "n022003l"] ["nimbusmonopsbold", "nimbusmonolbold", "n022004l"]
                 ["nimbusmonopsitalic", "nimbusmonolreguobli", "n022023l"]
                 ["nimbusmonopsbolditalic", "nimbusmonolboldobli", "n022024l"]
urwBookman = Fam ["urwbookmanlight", "urwbookmanllight", "b018012l"] ["urwbookmandemi", "urwbookmanldemibold", "b018015l"]
                 ["urwbookmanlightitalic", "urwbookmanllightital", "b018032l"]
                 ["urwbookmandemiitalic", "urwbookmanldemiboldital", "b018035l"]
urwGothic = Fam ["urwgothicbook", "urwgothiclbook", "a010013l"] ["urwgothicdemi", "urwgothicldemi", "a010015l"]
                ["urwgothicbookoblique", "urwgothiclbookobli", "a010033l"]
                ["urwgothicdemioblique", "urwgothicldemiobli", "a010035l"]
p052 = Fam ["p052roman", "p052regular", "urwpalladiolroma", "p052003l"] ["p052bold", "urwpalladiolbold", "p052004l"]
           ["p052italic", "urwpalladiolital", "p052023l"] ["p052bolditalic", "urwpalladiolboldital", "p052024l"]
c059 = Fam ["c059roman", "c059regular", "centuryschlroma", "c059013l"] ["c059bold", "centuryschlbold", "c059016l"]
           ["c059italic", "centuryschlital", "c059033l"] ["c059bdita", "c059bolditalic", "centuryschlboldital", "c059036l"]
z003 = Fam ["z003mediumitalic", "urwchancerylmediital", "z003034l"] [] [] []

symbolFam, dingbatsFam :: Fam
symbolFam = Fam ["standardsymbolsps", "standardsymlregu", "s050000l", "symbol", "symbolmt"] [] [] []
dingbatsFam = Fam ["d050000l", "dingbats", "zapfdingbats", "zapfdingbatsitc"] [] [] []

liberationSans, liberationSansNarrow, liberationSerif, liberationMono :: Fam
liberationSans = std "liberationsans"
liberationSansNarrow = std "liberationsansnarrow"
liberationSerif = std "liberationserif"
liberationMono = std "liberationmono"

-- Windows core fonts (8.3-style names) and their macOS spellings.
arialFam, timesNRFam, courierNewFam, georgiaFam, verdanaFam, tahomaFam, calibriFam, cambriaFam, consolasFam, segoeFam :: Fam
arialFam = Fam ["arial", "arialmt", "arialregular"] ["arialbd", "arialbold", "arialboldmt"]
               ["ariali", "arialitalic", "arialitalicmt"] ["arialbi", "arialbolditalic", "arialbolditalicmt"]
timesNRFam = Fam ["times", "timesnewroman", "timesnewromanpsmt", "timesnewromanregular"]
                 ["timesbd", "timesnewromanbold", "timesnewromanpsboldmt"]
                 ["timesi", "timesnewromanitalic", "timesnewromanpsitalicmt"]
                 ["timesbi", "timesnewromanbolditalic", "timesnewromanpsbolditalicmt"]
courierNewFam = Fam ["cour", "couriernew", "couriernewpsmt"] ["courbd", "couriernewbold"]
                    ["couri", "couriernewitalic"] ["courbi", "couriernewbolditalic"]
georgiaFam = Fam ["georgia"] ["georgiab", "georgiabold"] ["georgiai", "georgiaitalic"] ["georgiaz", "georgiabolditalic"]
verdanaFam = Fam ["verdana"] ["verdanab", "verdanabold"] ["verdanai", "verdanaitalic"] ["verdanaz", "verdanabolditalic"]
tahomaFam = Fam ["tahoma"] ["tahomabd", "tahomabold"] ["tahoma"] ["tahomabd"]
calibriFam = Fam ["calibri", "carlitoregular", "carlito"] ["calibrib", "carlitobold"] ["calibrii", "carlitoitalic"] ["calibriz", "carlitobolditalic"]
cambriaFam = Fam ["cambria", "caladearegular", "caladea"] ["cambriab", "caladeabold"] ["cambriai", "caladeaitalic"] ["cambriaz", "caladeabolditalic"]
consolasFam = Fam ["consola", "consolas", "inconsolataregular", "inconsolata", "menlo", "monaco"]
                  ["consolab", "consolasbold", "inconsolatabold", "menlobold"]
                  ["consolai", "consolasitalic", "menloitalic"] ["consolaz", "consolasbolditalic", "menlobolditalic"]
segoeFam = Fam ["segoeui"] ["segoeuib", "segoeuibold"] ["segoeuii", "segoeuiitalic"] ["segoeuiz", "segoeuibolditalic"]

-- macOS collections carry every style in one file; the caller picks the
-- face by 'Cmedit.Font.fontStyle'.
macHelvetica, macTimes, macCourier :: Fam
-- A @#ext@ suffix restricts a stem to one extension, which is what tells
-- macOS's Times.ttc apart from Windows's times.ttf.
macHelvetica = let s = ["helvetica#.ttc", "helveticaneue#.ttc"] in Fam s s s s
macTimes = let s = ["times#.ttc", "timesroman#.ttc"] in Fam s s s s
macCourier = let s = ["courier#.ttc"] in Fam s s s s

dejavuSans, dejavuSerif, dejavuMono, notoSans, notoSerif, notoMono, freeSans, freeSerif, freeMono :: Fam
dejavuSans = Fam ["dejavusans"] ["dejavusansbold"] ["dejavusansoblique"] ["dejavusansboldoblique"]
dejavuSerif = Fam ["dejavuserif"] ["dejavuserifbold"] ["dejavuserifitalic"] ["dejavuserifbolditalic"]
dejavuMono = Fam ["dejavusansmono"] ["dejavusansmonobold"] ["dejavusansmonooblique"] ["dejavusansmonoboldoblique"]
notoSans = std "notosans"
notoSerif = std "notoserif"
notoMono = Fam ["notosansmonoregular", "notomonoregular", "notosansmono"] ["notosansmonobold"] [] []
freeSans = Fam ["freesans"] ["freesansbold"] ["freesansoblique"] ["freesansboldoblique"]
freeSerif = Fam ["freeserif"] ["freeserifbold"] ["freeserifitalic"] ["freeserifbolditalic"]
freeMono = Fam ["freemono"] ["freemonobold"] ["freemonooblique"] ["freemonoboldoblique"]

-- Math faces (plan 0043): every one regular-only. Windows ships Cambria
-- Math as the second face of cambria.ttc; the loader reads a collection's
-- first face (Cambria), which still beats a face with no math glyphs.
stixTwoMath, latinModernMath, dejavuMath, notoSansMath, otherMath, cambriaTtc :: Fam
stixTwoMath = one ["stixtwomathregular", "stixtwomath", "stix2math", "stixmathregular", "stixmath"]
latinModernMath = one ["latinmodernmath", "lmmath"]
dejavuMath = one ["dejavumathtexgyre", "texgyredejavumath"]
notoSansMath = one ["notosansmathregular", "notosansmath"]
otherMath = one [ "texgyretermesmath", "texgyrepagellamath", "texgyrebonummath", "texgyrescholamath"
                , "libertinusmathregular", "libertinusmath", "xitsmathregular", "xitsmath", "asanamath"
                , "firamathregular" ]
cambriaTtc = one ["cambria#.ttc"]

-- | A family with one style (the ranking falls back to it for every style).
one :: [String] -> Fam
one r = Fam r [] [] []

-- Faces that draw the Unicode characters the symbol fonts' codes map to,
-- in coverage order (Noto Sans Symbols 2 and Symbola carry the Unicode 7
-- Wingdings additions; DejaVu Sans the common bullets and arrows).
symbolUnicodeFams :: [Fam]
symbolUnicodeFams =
  [ one ["notosanssymbols2regular", "notosanssymbols2"], one ["seguisym", "segoeuisymbol"]
  , one ["applesymbols"], one ["symbola", "symbolahint"], dejavuSans
  , Fam ["notosanssymbolsregular", "notosanssymbols"] ["notosanssymbolsbold"] [] []
  , one ["opens", "opensymbol"], freeSerif ]

-- The real symbol font files, by family (Windows 8.3 names, macOS names).
symbolFileFam :: String -> [Fam]
symbolFileFam f = case f of
  "wingdings" -> [one ["wingding", "wingdings"]]
  "wingdings2" -> [one ["wingdng2", "wingdings2"]]
  "wingdings3" -> [one ["wingdng3", "wingdings3"]]
  "webdings" -> [one ["webdings"]]
  _ -> []

-- CJK faces. Noto CJK and Source Han cover all four regions in one
-- collection (the loader takes its first face: Japanese glyph forms for
-- Noto, which every Han character still has); the rest are the regions'
-- own system fonts on Windows, macOS and Linux.
notoSansCJK, notoSerifCJK, sourceHanSans, sourceHanSerif :: Fam
notoSansCJK = cjkFam "notosanscjk"
notoSerifCJK = cjkFam "notoserifcjk"
sourceHanSans = cjkFam "sourcehansans"
sourceHanSerif = cjkFam "sourcehanserif"

cjkFam :: String -> Fam
cjkFam n = Fam [ n ++ r ++ "regular" | r <- regs ] [ n ++ r ++ "bold" | r <- regs ] [] []
  where regs = ["", "jp", "sc", "tc", "kr", "hk"]

cjkRegional :: Bool -> Region -> [Fam]
cjkRegional serif r = case (serif, r) of
  (False, RJp) -> [ Fam ["yugothr", "yugothm", "meiryo", "msgothic"] ["yugothb", "meiryob"] [] []
                  , Fam ["ヒラギノ角ゴシックw3", "ヒラギノ角ゴpronw3", "ヒラギノ角ゴprow3"] ["ヒラギノ角ゴシックw6", "ヒラギノ角ゴpronw6", "ヒラギノ角ゴprow6"] [] []
                  , one ["ipagp", "ipag", "ipaexg"], one ["takaopgothic", "takaogothic"] ]
  (True, RJp)  -> [ Fam ["yumin", "msmincho"] ["yumindb"] [] []
                  , Fam ["ヒラギノ明朝pron", "ヒラギノ明朝pronw3", "ヒラギノ明朝prow3"] ["ヒラギノ明朝pronw6", "ヒラギノ明朝prow6"] [] []
                  , one ["ipamp", "ipam", "ipaexm"], one ["takaopmincho", "takaomincho"]
                  , one ["hanamina"] ]
  (False, RSc) -> [ Fam ["msyh", "deng", "simhei"] ["msyhbd", "dengb"] [] []
                  , one ["pingfang", "hiraginosansgb", "stheitilight", "stheitimedium"]
                  , one ["wqymicrohei"], one ["wqyzenhei"] ]
  (True, RSc)  -> [ one ["simsun", "nsimsun"], one ["songti", "stsong"], one ["uming"] ]
  (False, RTc) -> [ Fam ["msjh"] ["msjhbd"] [] [], one ["pingfang"], one ["wqymicrohei"], one ["wqyzenhei"] ]
  (True, RTc)  -> [ one ["mingliu", "pmingliu"], one ["songti"], one ["uming"] ]
  (False, RKr) -> [ Fam ["malgun", "gulim"] ["malgunbd"] [] [], one ["applesdgothicneo"]
                  , Fam ["nanumgothic"] ["nanumgothicbold"] [] [], Fam ["undotum"] ["undotumbold"] [] [] ]
  (True, RKr)  -> [ one ["batang"], one ["applemyungjo"]
                  , Fam ["nanummyeongjo"] ["nanummyeongjobold"] [] [], Fam ["unbatang"] ["unbatangbold"] [] [] ]
  (_, RAny)    -> []

-- | The CJK faces as the ranking's two tiers. Faithful (each tried in the
-- exact style first): the pan-CJK collections of the same kind, the
-- region's own fonts of that kind and, for a sans, Droid Sans Fallback
-- (every region's characters; with no region, every region's fonts of the
-- kind). Generic, after them: the pan-CJK collections of the other kind,
-- the region's other kind, the other regions' fonts (same kind first),
-- Arial Unicode. So "SimSun" bold takes Noto Serif CJK Regular over Noto
-- Sans CJK Bold, and over a Japanese mincho's bold.
cjkTiers :: Bool -> Region -> ([Fam], [Fam])
cjkTiers serif r = (faithful, generic)
  where
    (same, other) = if serif then ([notoSerifCJK, sourceHanSerif], [notoSansCJK, sourceHanSans])
                             else ([notoSansCJK, sourceHanSans], [notoSerifCJK, sourceHanSerif])
    others = filter (/= r) [RJp, RSc, RTc, RKr]
    droid = one ["droidsansfallbackfull", "droidsansfallback"]
    faithful = same ++ cjkRegional serif r ++ (if r == RAny then concatMap (cjkRegional serif) others else [])
               ++ [ droid | not serif ]
    generic = other ++ cjkRegional (not serif) r
              ++ (if r == RAny then [] else concatMap (cjkRegional serif) others)
              ++ concatMap (cjkRegional (not serif)) others
              ++ [ droid | serif ] ++ [one ["arialunicode", "arialunicodems", "arialuni"]]

sansFallback, serifFallback, monoFallback :: [Fam]
sansFallback = [dejavuSans, notoSans, freeSans, liberationSans, nimbusSans, arialFam]
serifFallback = [dejavuSerif, notoSerif, freeSerif, liberationSerif, nimbusRoman, timesNRFam]
monoFallback = [dejavuMono, notoMono, freeMono, liberationMono, nimbusMono, courierNewFam]

-- | Ranked file families for a class: the faithful substitutes, and the
-- generic fallbacks for its kind.
familiesFor :: String -> FontClass -> Bool -> Bool -> ([Fam], [Fam])
familiesFor famN cls mono serif = case cls of
  -- The CJK classes split their own tiers (see 'cjkTiers').
  ClsCJKSans -> let (f, g) = cjkTiers False region in (f, g ++ sansFallback)
  ClsCJKSerif -> let (f, g) = cjkTiers True region in (f, g ++ serifFallback)
  _ -> familiesFor' famN cls mono serif
  where region = maybe RAny snd (cjkFamily famN)

familiesFor' :: String -> FontClass -> Bool -> Bool -> ([Fam], [Fam])
familiesFor' famN cls mono serif = splitFallback $ case cls of
  ClsHelvetica -> [nimbusSans, macHelvetica, liberationSans, arialFam] ++ sansFallback
  ClsHelveticaNarrow -> [nimbusSansNarrow, liberationSansNarrow, nimbusSans, liberationSans] ++ sansFallback
  ClsArial -> [liberationSans, arialFam, nimbusSans, macHelvetica] ++ sansFallback
  ClsTimes -> [nimbusRoman, macTimes, liberationSerif, timesNRFam] ++ serifFallback
  ClsTimesNewRoman -> [liberationSerif, timesNRFam, nimbusRoman, macTimes] ++ serifFallback
  ClsCourier -> [nimbusMono, macCourier, liberationMono, courierNewFam] ++ monoFallback
  ClsCourierNew -> [liberationMono, courierNewFam, nimbusMono, macCourier] ++ monoFallback
  ClsSymbol -> [symbolFam] ++ sansFallback
  ClsDingbats -> [dingbatsFam] ++ sansFallback
  ClsBookman -> [urwBookman] ++ serifFallback
  ClsAvantGarde -> [urwGothic] ++ sansFallback
  ClsPalatino -> [p052] ++ serifFallback
  ClsNewCentury -> [c059] ++ serifFallback
  ClsZapfChancery -> [z003] ++ serifFallback
  ClsCalibri -> [calibriFam] ++ sansFallback
  ClsCambria -> [cambriaFam] ++ serifFallback
  ClsGeorgia -> [georgiaFam] ++ serifFallback
  ClsVerdana -> [verdanaFam, dejavuSans] ++ sansFallback
  ClsTahoma -> [tahomaFam, dejavuSans] ++ sansFallback
  ClsSegoe -> [segoeFam] ++ sansFallback
  ClsGaramond -> [std "ebgaramond", std "garamond", p052] ++ serifFallback
  ClsConsolas -> [consolasFam] ++ monoFallback
  ClsMath -> [stixTwoMath, latinModernMath, dejavuMath, notoSansMath, otherMath, cambriaTtc] ++ serifFallback
  ClsWingdings -> symbolFileFam famN ++ symbolUnicodeFams ++ sansFallback
  ClsCJKSans -> sansFallback     -- handled by 'familiesFor'
  ClsCJKSerif -> serifFallback
  ClsSans -> sansFallback
  ClsSerif -> serifFallback
  ClsMono -> monoFallback
  ClsCursive -> [z003] ++ serifFallback
  ClsFantasy -> sansFallback
  ClsOther
    | mono -> monoFallback
    | serif -> serifFallback
    | otherwise -> sansFallback
  where
    -- Everything before the generic list is a faithful substitute.
    splitFallback fs = let k = length fs - genericLen in (take k fs, drop k fs)
    genericLen = length sansFallback   -- all three generic lists are this long

------------------------------------------------------------------------------
-- Ranking

fontFileExts :: [String]
fontFileExts = [".otf", ".ttf", ".ttc", ".otc", ".t1", ".pfb", ".pfa"]

-- | Ranked candidate files for a request (best first, no duplicates). Empty
-- only when the list holds no usable font file at all.
substituteFor :: [FilePath] -> FontRequest -> [FilePath]
substituteFor files req = substituteForClass files (classifyFamily famN) req
  where (famN, _, _) = parseFamilyName (frFamily req)

-- | 'substituteFor' with the class given instead of derived from the
-- family: a layout's per-character fallback asks for "a CJK face"
-- ('ClsCJKSans'), "a math face" ('ClsMath') or "a face for these symbols"
-- ('ClsWingdings') whatever the run's own font was. The family as written
-- is still tried literally first, and still picks the CJK region and the
-- symbol font file. @substituteFor files req@ is exactly
-- @substituteForClass files (classifyFamily family) req@.
substituteForClass :: [FilePath] -> FontClass -> FontRequest -> [FilePath]
substituteForClass files cls req = nub (literal ++ tabled ++ anyFont)
  where
    (famN, nameBold, nameItalic) = parseFamilyName (frFamily req)
    bold = frBold req || nameBold
    italic = frItalic req || nameItalic
    want = (if bold then 1 else 0) + (if italic then 2 else 0) :: Style
    -- Style preference: exact, then the nearest (drop italic, drop bold,
    -- regular), then whatever is left.
    styleOrder = nub [want, want `mod` 2, (want `div` 2) * 2, 0, 1, 2, 3]
    index :: M.Map String [FilePath]
    index = M.fromListWith (flip (++))
              [ (stemOf f, [f]) | f <- files, extRank f < length fontFileExts ]
    lookupStem s = case break (== '#') s of
      (st, '#' : ext) -> [ f | f <- lookupStem st, map toLower (reverse (take (length ext) (reverse f))) == ext ]
      _ -> sortOn extRank (M.findWithDefault [] s index)
    -- The family as written, with each style spelling.
    literalStems st = case st of
      0 -> [famN ++ "regular", famN, famN ++ "roman", famN ++ "book", famN ++ "medium"]
      1 -> [famN ++ "bold", famN ++ "bd", famN ++ "b"]
      2 -> [famN ++ "italic", famN ++ "oblique", famN ++ "it", famN ++ "i"]
      _ -> [famN ++ "bolditalic", famN ++ "boldoblique", famN ++ "bi", famN ++ "z"]
    literal | length famN < 3 = []
            | otherwise = concat [ concatMap lookupStem (literalStems st) | st <- styleOrder ]
    (faithful, generic) = familiesFor famN cls (frMono req) (frSerif req)
    -- Exact style across the faithful substitutes, then their other styles,
    -- and only then the generic fallbacks (exact style first again): the
    -- right design in the wrong weight beats the wrong design.
    tabled = concat [ concatMap lookupStem (stems st fam) | st <- styleOrder, fam <- faithful ]
          ++ concat [ concatMap lookupStem (stems st fam) | st <- styleOrder, fam <- generic ]
    -- Last resort: any font file at all, so a caller always has something.
    anyFont = sortOn extRank [ f | f <- files, extRank f < length fontFileExts ]

-- | Lower-case alphanumerics of the file name without its extension.
stemOf :: FilePath -> String
stemOf f = filter isAlphaNum (map toLower (dropExt (baseName f)))

baseName :: FilePath -> FilePath
baseName = reverse . takeWhile (\c -> c /= '/' && c /= '\\') . reverse

dropExt :: FilePath -> FilePath
dropExt n = case break (== '.') (reverse n) of
  (_, '.' : rest) | not (null rest) -> reverse rest
  _ -> n

-- | Preference among the same design's file formats: OpenType/TrueType
-- (which carry a Unicode cmap) before Type 1. Unknown extensions sort past
-- the end, which is how non-font files are excluded.
extRank :: FilePath -> Int
extRank f = let e = map toLower (extOf (baseName f))
            in fromMaybe (length fontFileExts) (lookup e (zip fontFileExts [0 ..]))
  where extOf n = case break (== '.') (reverse n) of
          (e, '.' : _) -> '.' : reverse e
          _ -> ""


------------------------------------------------------------------------------
-- Symbol fonts

-- | The symbol fonts whose character codes are not their meaning. A Word
-- document names them and writes their codes in the private use area
-- (@w:sym w:char="F0B7"@, or a run of U+F0xx text), so that only the real
-- font draws them; with a substitute, the codes must first become the
-- Unicode characters they stand for.
data SymbolFont
  = SymSymbol       -- ^ Adobe\/Microsoft Symbol (Greek, math, the default bullet).
  | SymWingdings
  | SymWingdings2   -- ^ No table yet: 'puaToUnicode' answers 'Nothing'.
  | SymWingdings3   -- ^ No table yet.
  | SymWebdings     -- ^ No table yet.
  | SymDingbats     -- ^ ITC Zapf Dingbats (the PDF standard-14 font).
  deriving (Eq, Show)

-- | Which symbol font a family as written is, if any.
symbolFontOf :: Text -> Maybe SymbolFont
symbolFontOf fam = case famN of
  "wingdings" -> Just SymWingdings
  "wingdings2" -> Just SymWingdings2
  "wingdings3" -> Just SymWingdings3
  "webdings" -> Just SymWebdings
  _ -> case classifyFamily famN of
         ClsSymbol -> Just SymSymbol
         ClsDingbats -> Just SymDingbats
         _ -> Nothing
  where (famN, _, _) = parseFamilyName fam

-- | The Unicode character a symbol font's code stands for. The code may be
-- given as Word writes it, in the private use area (U+F020..U+F0FF, the
-- font's byte plus 0xF000, which is also how the fonts' own @(3,0)@ cmaps
-- address them), or as the byte itself (U+0020..U+00FF: plain text in a
-- run set in Symbol, where "a" is α). 'Nothing' for a code the font leaves
-- empty, one outside both ranges, and every code of a font without a table.
--
-- Use it only when the face actually chosen has no glyph for the code
-- ('Cmedit.Font.glyphForChar' on the original character): the real
-- Wingdings draws U+F0D8 itself, a substitute draws U+2B9A.
puaToUnicode :: SymbolFont -> Char -> Maybe Char
puaToUnicode sf c
  | o >= 0xF020 && o <= 0xF0FF = look (o - 0xF000)
  | o >= 0x20 && o <= 0xFF = look o
  | otherwise = Nothing
  where
    o = ord c
    look k = chr <$> IM.lookup k (symbolTable sf)

-- | 'puaToUnicode' for a family as written ('Nothing' if it is not a
-- symbol font).
puaToUnicodeFor :: Text -> Char -> Maybe Char
puaToUnicodeFor fam c = symbolFontOf fam >>= \sf -> puaToUnicode sf c

-- | 'puaToUnicode' and then, for the codes whose exact character only the
-- newer symbol faces carry (Unicode 7's Wingdings additions), the nearest
-- characters common fonts do draw, best first: a layout tries each in its
-- fallback faces and draws the first one found. Empty when there is no
-- mapping.
puaCandidates :: SymbolFont -> Char -> [Char]
puaCandidates sf c = case puaToUnicode sf c of
  Nothing -> []
  Just u -> u : map chr (IM.findWithDefault [] (ord u) nearest)
  where
    nearest = IM.fromList
      [ (0x2B9A, [0x27A2, 0x25BA, 0x2192]), (0x2B98, [0x25C4, 0x2190]), (0x2B99, [0x25B2, 0x2191])
      , (0x2B9B, [0x25BC, 0x2193])
      , (0x1F868, [0x2190]), (0x1F869, [0x2191]), (0x1F86A, [0x2794, 0x2192]), (0x1F86B, [0x2193])
      , (0x1F878, [0x2190]), (0x1F879, [0x2191]), (0x1F87A, [0x2192]), (0x1F87B, [0x2193])
      , (0x2B88, [0x2190]), (0x2B89, [0x2191]), (0x2B8A, [0x2192]), (0x2B8B, [0x2193])
      , (0x2714, [0x2713]), (0x1F5F6, [0x2718, 0x2717]), (0x1F5F7, [0x2612]), (0x1F5F9, [0x2611])
      , (0x1F53E, [0x25CB]), (0x1F53F, [0x25CB]), (0x1F786, [0x25CB]), (0x1F788, [0x25CB])
      , (0x26AA, [0x25CB]), (0x1F790, [0x25A1]), (0x2B25, [0x25C6]), (0x2B27, [0x25C6])
      , (0x29EB, [0x25C6]), (0x1F7C2, [0x2726]), (0x2BD0, [0x2316]), (0x2BD1, [0x2316])
      , (0x2BB9, [0x2327]) ]

symbolTable :: SymbolFont -> IM.IntMap Int
symbolTable sf = case sf of
  SymSymbol -> symbolUni
  SymWingdings -> wingdingsUni
  SymDingbats -> dingbatsUni
  _ -> IM.empty

-- | Adobe's Symbol encoding to Unicode (the glyph names of its standard
-- encoding, through the Adobe Glyph List), with the letters as Greek
-- letters rather than AGL's compatibility picks (Delta U+0394, not U+2206
-- INCREMENT; Omega U+03A9, not OHM SIGN; mu U+03BC, not MICRO SIGN), since
-- in a document they are Greek text, and the parts of the big delimiters
-- as the Unicode bracket pieces. Code 0x60 (radical extender) and 0xF0
-- (Apple's logo) have no character.
symbolUni :: IM.IntMap Int
symbolUni = IM.fromList $
  [ (c, c) | c <- [0x20, 0x21, 0x23, 0x25, 0x26, 0x28, 0x29, 0x2B, 0x2C, 0x2E, 0x2F] ++ [0x30 .. 0x3F]
                  ++ [0x5B, 0x5D, 0x5F, 0x7B, 0x7C, 0x7D] ] ++
  [ (0x22, 0x2200), (0x24, 0x2203), (0x27, 0x220B), (0x2A, 0x2217), (0x2D, 0x2212), (0x40, 0x2245)
  , (0x5C, 0x2234), (0x5E, 0x22A5), (0x7E, 0x223C) ] ++
  zip [0x41 ..] [ 0x391, 0x392, 0x3A7, 0x394, 0x395, 0x3A6, 0x393, 0x397, 0x399, 0x3D1, 0x39A, 0x39B, 0x39C
                , 0x39D, 0x39F, 0x3A0, 0x398, 0x3A1, 0x3A3, 0x3A4, 0x3A5, 0x3C2, 0x3A9, 0x39E, 0x3A8, 0x396 ] ++
  zip [0x61 ..] [ 0x3B1, 0x3B2, 0x3C7, 0x3B4, 0x3B5, 0x3C6, 0x3B3, 0x3B7, 0x3B9, 0x3D5, 0x3BA, 0x3BB, 0x3BC
                , 0x3BD, 0x3BF, 0x3C0, 0x3B8, 0x3C1, 0x3C3, 0x3C4, 0x3C5, 0x3D6, 0x3C9, 0x3BE, 0x3C8, 0x3B6 ] ++
  zip [0xA0 ..] [ 0x20AC, 0x3D2, 0x2032, 0x2264, 0x2044, 0x221E, 0x192, 0x2663, 0x2666, 0x2665, 0x2660
                , 0x2194, 0x2190, 0x2191, 0x2192, 0x2193, 0xB0, 0xB1, 0x2033, 0x2265, 0xD7, 0x221D, 0x2202
                , 0x2022, 0xF7, 0x2260, 0x2261, 0x2248, 0x2026, 0x23D0, 0x23AF, 0x21B5, 0x2135, 0x2111
                , 0x211C, 0x2118, 0x2297, 0x2295, 0x2205, 0x2229, 0x222A, 0x2283, 0x2287, 0x2284, 0x2282
                , 0x2286, 0x2208, 0x2209, 0x2220, 0x2207, 0xAE, 0xA9, 0x2122, 0x220F, 0x221A, 0x22C5
                , 0xAC, 0x2227, 0x2228, 0x21D4, 0x21D0, 0x21D1, 0x21D2, 0x21D3, 0x25CA, 0x2329, 0xAE
                , 0xA9, 0x2122, 0x2211, 0x239B, 0x239C, 0x239D, 0x23A1, 0x23A2, 0x23A3, 0x23A7, 0x23A8
                , 0x23A9, 0x23AA ] ++
  zip [0xF1 ..] [ 0x232A, 0x222B, 0x2320, 0x23AE, 0x2321, 0x239E, 0x239F, 0x23A0, 0x23A4, 0x23A5
                , 0x23A6, 0x23AB, 0x23AC, 0x23AD ]

-- | Wingdings to Unicode, after the Unicode 7.0 Wingdings\/Webdings
-- mapping (which is why many targets are in the U+1F300.. blocks: those
-- characters were encoded /for/ these fonts). Codes whose mapping is not
-- certain here (0x96..0x9D, 0xA0, 0xC3..0xD4, the diagonal arrows
-- 0xE3..0xE6, 0xEB..0xEE, 0xF5..0xFA) are left out: no character beats a
-- wrong one.
wingdingsUni :: IM.IntMap Int
wingdingsUni = IM.fromList $
  [ (0x20, 0x20) ] ++
  zip [0x21 ..] [ 0x1F589, 0x2702, 0x2701, 0x1F453, 0x1F56D, 0x1F56E, 0x1F56F, 0x1F57F, 0x2706, 0x1F582
                , 0x1F583, 0x1F4EA, 0x1F4EB, 0x1F4EC, 0x1F4ED, 0x1F5C0, 0x1F5C1, 0x1F5CE, 0x1F5CF, 0x1F5D0
                , 0x1F5C4, 0x231B, 0x1F5AE, 0x1F5B0, 0x1F5B2, 0x1F5B3, 0x1F5B4, 0x1F5AB, 0x1F5AC, 0x2707
                , 0x270D, 0x1F58E, 0x270C, 0x1F44C, 0x1F44D, 0x1F44E, 0x261C, 0x261E, 0x261D, 0x261F
                , 0x1F590, 0x263A, 0x1F610, 0x2639, 0x1F4A3, 0x2620, 0x1F3F3, 0x1F3F1, 0x2708, 0x263C
                , 0x1F4A7, 0x2744, 0x1F546, 0x271E, 0x1F548, 0x2720, 0x2721, 0x262A, 0x262F, 0x950, 0x2638 ] ++
  zip [0x5E ..] [0x2648 .. 0x2653] ++
  zip [0x6A ..] [ 0x1F670, 0x1F675, 0x25CF, 0x1F53E, 0x25A0, 0x25A1, 0x1F790, 0x2751, 0x2752, 0x2B27
                , 0x29EB, 0x25C6, 0x2756, 0x2B25, 0x2327, 0x2BB9, 0x2318, 0x1F3F5, 0x1F3F6, 0x1F676, 0x1F677 ] ++
  [ (0x80, 0x24EA) ] ++ zip [0x81 ..] [0x2460 .. 0x2469] ++ [ (0x8B, 0x24FF) ] ++ zip [0x8C ..] [0x2776 .. 0x277F] ++
  [ (0x9E, 0xB7), (0x9F, 0x2022) ] ++
  zip [0xA1 ..] [ 0x26AA, 0x1F786, 0x1F788, 0x25C9, 0x25CE, 0x1F53F, 0x25AA, 0x25FB, 0x1F7C2, 0x2726
                , 0x2605, 0x2736, 0x2734, 0x2739, 0x2735, 0x2BD0, 0x2316, 0x27E1, 0x2311, 0x2BD1, 0x272A, 0x2730 ] ++
  zip [0xB7 ..] [0x1F550 .. 0x1F55B] ++
  zip [0xD5 ..] [ 0x232B, 0x2326, 0x2B98, 0x2B9A, 0x2B99, 0x2B9B, 0x2B88, 0x2B8A, 0x2B89, 0x2B8B
                , 0x1F868, 0x1F86A, 0x1F869, 0x1F86B ] ++
  zip [0xE7 ..] [0x1F878, 0x1F87A, 0x1F879, 0x1F87B] ++
  zip [0xEF ..] [0x21E6, 0x21E8, 0x21E7, 0x21E9, 0x2B04, 0x21F3] ++
  [ (0xFB, 0x1F5F6), (0xFC, 0x2714), (0xFD, 0x1F5F7), (0xFE, 0x1F5F9) ]

-- | ITC Zapf Dingbats to Unicode: the Dingbats block was laid out after
-- this font, so code @c@ is mostly U+2700 + (c - 0x20); the codes whose
-- slot there was left empty (the character already existed) map to the
-- older character, as Adobe's own table does.
dingbatsUni :: IM.IntMap Int
dingbatsUni = IM.fromList $
  [ (0x20, 0x20) ] ++
  [ (c, IM.findWithDefault (0x2700 + c - 0x20) c holes) | c <- [0x21 .. 0x7E] ] ++
  zip [0xA1 ..] [0x2761 .. 0x2767] ++
  [ (0xA8, 0x2663), (0xA9, 0x2666), (0xAA, 0x2665), (0xAB, 0x2660) ] ++
  zip [0xAC ..] [0x2460 .. 0x2469] ++
  zip [0xB6 ..] [0x2776 .. 0x2794] ++
  [ (0xD5, 0x2192), (0xD6, 0x2194), (0xD7, 0x2195) ] ++
  zip [0xD8 ..] [0x2798 .. 0x27AF] ++
  zip [0xF1 ..] [0x27B1 .. 0x27BE]
  where
    holes = IM.fromList [ (0x25, 0x260E), (0x2A, 0x261B), (0x2B, 0x261E), (0x48, 0x2605), (0x6C, 0x25CF)
                        , (0x6E, 0x25A0), (0x73, 0x25B2), (0x74, 0x25BC), (0x75, 0x25C6), (0x77, 0x25D7) ]
