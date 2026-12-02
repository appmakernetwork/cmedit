{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# OPTIONS_GHC -fno-omit-yields #-}
{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE OverloadedStrings #-}
-- | OMML equations for the graphical page view (plan 0043, workstream F): a
-- 'MathIR' in, a measured box of drawing commands out.
--
-- __'MathParseEnv' and the signatures of 'parseMath' and 'layoutMath' are
-- a frozen contract__ (@docs\/plans\/completed\/0043-contracts.md@);
-- workstream F owns the bodies and everything else in this module (its
-- @MathBox@ engine included). F owns both halves, the OMML parser and the
-- typesetter; workstream A only calls 'parseMath' where it meets an
-- equation.
--
-- __Constants.__ The typesetter uses TeXbook Appendix G-style parameters
-- scaled from the font size (rule thickness, script shifts, fraction
-- clearances), with the math axis height and x-height derived from glyph ink
-- bounds via 'TextKit.tkGlyphBox' where available.
--
-- An equation is the one object whose size is not in the XML, so the
-- /layout/ calls this to measure it (and discards the commands), and the
-- painter calls it again to draw it. Both calls get a 'TextKit' built from
-- the same face table, so the function being pure is what guarantees the
-- two agree.
module Cmedit.MathLayout
  ( -- * Parsing
    MathParseEnv(..)
  , parseMath
  , parseMathPr
    -- * Typesetting
  , layoutMath
    -- * Bounds (for tests)
  , maxMathNodes
  , maxMathRunChars
  , maxMathChars
  , maxMathGlyphs
    -- * TeX styles, metrics and alphabets (for tests)
  , TeXStyle(..)
  , MathMetrics(..)
  , mathMetrics
  , mathAlphaChar
  ) where

import Data.Char (chr, isSpace, ord)
import Data.List (foldl', nub)
import Data.Maybe (fromMaybe, isJust)
import qualified Data.Text as T

import Cmedit.DocModel
import Cmedit.DocObject
import Cmedit.Geom (Affine(..), Path, Pt(..), Rect(..), Seg(..), identityA, rectPath, translateA)
import Cmedit.Scene
  ( Cmd(..), Color(..), FillRule(..), LineCap(..), LineJoin(..), Paint(..)
  , StrokeStyle(..), black, defaultStroke )
import Cmedit.XmlNs
  ( Element(..), Ns(..), child, childElems, childVal, children, elIs
  , onOffChild, readInt, textOf, valOf )

------------------------------------------------------------------------------
-- Frozen parse environment

-- | What 'parseMath' needs from the document parser.
data MathParseEnv = MathParseEnv
  { meBase     :: !RunProps
      -- ^ The resolved run properties in force where the equation stands
      -- (the paragraph mark's, for a display equation): they become
      -- 'maProps', giving the equation its size and colour.
  , meMathFont :: !T.Text
      -- ^ The document's math font (@m:mathPr\/m:mathFont@ in the settings
      -- part; "Cambria Math" when it names none). The parser sets all four
      -- font slots of 'maProps' to it: 'meBase' carries the /body/ font,
      -- which is not what an equation is set in.
  , meRunProps :: RunProps -> Element -> RunProps
      -- ^ Apply a @w:rPr@ element found inside a math run (@m:r@) to
      -- inherited properties, with the document's whole style cascade:
      -- workstream A's resolver, passed in so this module needs none of A's
      -- modules. Total. F uses the result's colour and, for an @m:nor@
      -- run, the whole result as that run's 'msProps'.
  }

------------------------------------------------------------------------------
-- Bounds

maxMathNodes :: Int
maxMathNodes = 4096

-- | Maximum characters retained from a single math run (@m:r@ or @w:r@).
-- Generous for a long @\\text{…}@-style run.
maxMathRunChars :: Int
maxMathRunChars = 4096

-- | Maximum total characters retained across all runs in one equation.
-- Sized so a genuine long derivation (a 40-row @m:eqArr@ of 80-character
-- rows is 3 200) is never cut, while a hostile one costs at most about
-- 11 MB of scene (about 700 bytes a glyph, measured) and tens of ms.
maxMathChars :: Int
maxMathChars = 16384

-- | Maximum glyphs laid out and emitted in one equation (characters plus
-- operators, delimiters, accents and separators).
maxMathGlyphs :: Int
maxMathGlyphs = 16384

maxMatrixRows :: Int
maxMatrixRows = 256

maxMatrixCols :: Int
maxMatrixCols = 64

maxDelimElems :: Int
maxDelimElems = 256

maxEqArrRows :: Int
maxEqArrRows = 256

------------------------------------------------------------------------------
-- OMML Parser

addNoteList :: String -> [String] -> [String]
addNoteList msg ns
  | msg `elem` ns = ns
  | otherwise     = msg : ns

data ParseSt = ParseSt
  { psBudget     :: !Int
  , psCharBudget :: !Int
  , psNotes      :: ![String]
  }

newtype PM a = PM { runPM :: ParseSt -> (a, ParseSt) }

instance Functor PM where
  fmap f (PM g) = PM $ \s -> let (a, !s') = g s in (f a, s')

instance Applicative PM where
  pure a = PM $ \s -> (a, s)
  PM ff <*> PM fa = PM $ \s ->
    let (f, !s1) = ff s
        (a, !s2) = fa s1
    in (f a, s2)

instance Monad PM where
  PM fa >>= k = PM $ \s ->
    let (a, !s1) = fa s
    in runPM (k a) s1

addNote :: String -> PM ()
addNote msg = PM $ \s -> ((), s { psNotes = addNoteList msg (psNotes s) })

spendNode :: PM Bool
spendNode = PM $ \s ->
  if psBudget s <= 0
    then (False, s { psNotes = addNoteList "equation element budget reached" (psNotes s) })
    else (True, s { psBudget = psBudget s - 1 })

hasParseBudget :: PM Bool
hasParseBudget = PM $ \s -> (psBudget s > 0, s)

-- | Collect text chunks for a single run up to 'maxMathRunChars' and the
-- equation's remaining 'psCharBudget'. Scans at most the allowed prefix of
-- each chunk, detaches the retained 'Text' with 'T.copy', and records a note
-- if any non-empty text was truncated.
takeRunChunks :: [T.Text] -> PM T.Text
takeRunChunks chunks = PM $ \st ->
  let remEq = psCharBudget st
      lim = min maxMathRunChars remEq
      go !rem acc [] = (rem, acc, False)
      go !rem acc (c : cs)
        | T.null c = go rem acc cs
        | rem <= 0 = (0, acc, True)
        | otherwise =
            let (pref, rest) = T.splitAt rem c
            in if T.null rest
                 then go (rem - T.length pref) (pref : acc) cs
                 else (0, pref : acc, True)
      (remLeft, revAcc, truncated) = go lim [] chunks
      taken = lim - remLeft
      txt = T.copy (T.concat (reverse revAcc))
      notes'
        | not truncated = psNotes st
        | remEq <= maxMathRunChars = addNoteList "equation text capped" (psNotes st)
        | otherwise = addNoteList "math run text capped" (psNotes st)
      st' = st { psCharBudget = remEq - taken
               , psNotes = notes'
               }
  in (txt, st')

-- | Parse @m:mathPr@ from @word\/settings.xml@: returns the configured math
-- font (if present and non-empty) and notes for non-default @m:dispDef@ or
-- @m:brkBin@ settings.
parseMathPr :: Element -> (Maybe T.Text, [String])
parseMathPr el
  | not (elIs NsM "mathPr" el) = (Nothing, [])
  | otherwise =
      let mFont = case childVal NsM "mathFont" el of
                    Just t | not (T.null (T.strip t)) -> Just (T.copy (T.strip t))
                    _ -> Nothing
          dispNote = case onOffChild NsM "dispDef" el of
                       Just False -> ["mathPr dispDef=off ignored"]
                       _ -> []
          brkNote = case childVal NsM "brkBin" el of
                      Just v | T.toLower (T.strip v) /= "before" ->
                        ["mathPr brkBin=" ++ T.unpack (T.strip v) ++ " shown as before"]
                      _ -> []
      in (mFont, dispNote ++ brkNote)

-- | Read an equation: the element is an @m:oMath@ (inline) or an
-- @m:oMathPara@ (display; its @m:oMath@ children become one equation,
-- separated as rows of an 'MEqArr' when there are several).
--
-- The contract: total for any element; nesting is cut at 'maxMathDepth'
-- (deeper arguments become empty); every 'Text' is detached. 'Nothing'
-- means the element is not an equation at all: the caller then drops it.
-- The strings are notes for 'dmNotes'.
parseMath :: MathParseEnv -> Element -> (Maybe MathIR, [String])
parseMath env el
  | elIs NsM "oMathPara" el =
      let pr = child NsM "oMathParaPr" el
          jc = parseMathJc (pr >>= childVal NsM "jc")
          -- Optional inline m:mathPr (unusual, but handle gracefully).
          (inlineFont, prNotes) = case child NsM "mathPr" el of
            Just mp -> parseMathPr mp
            Nothing -> (Nothing, [])
          baseProps = mkMathBaseProps env inlineFont
          oMaths = take maxEqArrRows (children NsM "oMath" el)
          ((body, extraNotes), st) = runPM (parseParaBody env oMaths el) (ParseSt maxMathNodes maxMathChars [])
          notes = nub (prNotes ++ extraNotes ++ reverse (psNotes st))
      in (Just (MathIR True jc baseProps body), notes)
  | elIs NsM "oMath" el =
      let baseProps = mkMathBaseProps env Nothing
          (body, st) = runPM (parseSeq env False maxMathDepth (childElems el)) (ParseSt maxMathNodes maxMathChars [])
          notes = nub (reverse (psNotes st))
      in (Just (MathIR False MjLeft baseProps body), notes)
  | otherwise = (Nothing, [])

parseParaBody :: MathParseEnv -> [Element] -> Element -> PM ([MathNode], [String])
parseParaBody env oMaths paraEl = case oMaths of
  [] -> do
    let kids = [ c | c <- childElems paraEl, not (elIs NsM "oMathParaPr" c), not (elIs NsM "mathPr" c) ]
    ns <- parseSeq env False maxMathDepth kids
    return (ns, [])
  [single] -> do
    ns <- parseSeq env False maxMathDepth (childElems single)
    return (ns, [])
  many -> do
    rows <- mapM (\om -> parseSeq env True (maxMathDepth - 1) (childElems om)) many
    let truncNote = if length (children NsM "oMath" paraEl) > maxEqArrRows
                      then ["equation paragraph rows capped"]
                      else []
    return ([MEqArr rows], truncNote)

mkMathBaseProps :: MathParseEnv -> Maybe T.Text -> RunProps
mkMathBaseProps env mOverride =
  let raw = fromMaybe (meMathFont env) mOverride
      trimmed = T.strip raw
      mf = T.copy (if T.null trimmed then "Cambria Math" else trimmed)
      b = meBase env
  in b { rpFonts     = RunFonts mf mf mf mf HintDefault
       , rpBold      = False
       , rpItalic    = False
       , rpVertAlign = VertBaseline
       , rpPosition  = 0
       , rpCaps      = CapsNone
       , rpSpacing   = 0
       , rpScale     = 100
       }

parseMathJc :: Maybe T.Text -> MathJc
parseMathJc mv = case fmap (T.toLower . T.strip) mv of
  Just "left"        -> MjLeft
  Just "right"       -> MjRight
  Just "center"      -> MjCenter
  Just "centergroup" -> MjCenterGroup
  _                  -> MjCenter

parseSeq :: MathParseEnv -> Bool -> Int -> [Element] -> PM [MathNode]
parseSeq env inEq d els
  | d <= 0 = do
      if null els then return () else addNote "equation nesting capped"
      return []
  | otherwise = go [] els
  where
    go acc [] = return (concat (reverse acc))
    go acc (e : es) = do
      ok <- spendNode
      if not ok
        then return (concat (reverse acc))
        else do
          ns <- parseElemBody env inEq d e
          go (ns : acc) es

parseArg :: MathParseEnv -> Bool -> Int -> Maybe Element -> PM [MathNode]
parseArg _ _ _ Nothing = return []
parseArg env inEq d (Just el) = parseSeq env inEq (d - 1) (childElems el)

mapMWhileParseBudget :: (a -> PM b) -> [a] -> PM [b]
mapMWhileParseBudget f = go []
  where
    go acc [] = return (reverse acc)
    go acc (x : xs) = do
      ok <- hasParseBudget
      if not ok
        then return (reverse acc)
        else do
          y <- f x
          go (y : acc) xs

parseElemBody :: MathParseEnv -> Bool -> Int -> Element -> PM [MathNode]
parseElemBody env inEq d el
  -- Math run: m:r
  | elIs NsM "r" el = parseRun env inEq el

  -- Fraction: m:f
  | elIs NsM "f" el = do
      let fPr = child NsM "fPr" el
          ft = parseFracType (fPr >>= childVal NsM "type")
      num <- parseArg env False d (child NsM "num" el)
      den <- parseArg env False d (child NsM "den" el)
      return [MFrac ft num den]

  -- Radical: m:rad
  | elIs NsM "rad" el = do
      let rPr = child NsM "radPr" el
          degHide = fromMaybe False (rPr >>= onOffChild NsM "degHide")
      deg <- parseArg env False d (child NsM "deg" el)
      base <- parseArg env False d (child NsM "e" el)
      return [MRad degHide deg base]

  -- Superscript: m:sSup
  | elIs NsM "sSup" el = do
      base <- parseArg env False d (child NsM "e" el)
      sup <- parseArg env False d (child NsM "sup" el)
      return [MSup base sup]

  -- Subscript: m:sSub
  | elIs NsM "sSub" el = do
      base <- parseArg env False d (child NsM "e" el)
      sub <- parseArg env False d (child NsM "sub" el)
      return [MSub base sub]

  -- Sub-Superscript: m:sSubSup
  | elIs NsM "sSubSup" el = do
      base <- parseArg env False d (child NsM "e" el)
      sub <- parseArg env False d (child NsM "sub" el)
      sup <- parseArg env False d (child NsM "sup" el)
      return [MSubSup base sub sup]

  -- Pre-Sub-Superscript: m:sPre
  | elIs NsM "sPre" el = do
      sub <- parseArg env False d (child NsM "sub" el)
      sup <- parseArg env False d (child NsM "sup" el)
      base <- parseArg env False d (child NsM "e" el)
      return [MPre sub sup base]

  -- N-ary operator: m:nary
  | elIs NsM "nary" el = do
      let nPr = child NsM "naryPr" el
          ch = firstCharOr '\x222b' (nPr >>= childVal NsM "chr")
          defaultLoc = if isIntegralChar ch then LimSubSup else LimUndOvr
          limLoc = case fmap (T.toLower . T.strip) (nPr >>= childVal NsM "limLoc") of
                     Just "undovr" -> LimUndOvr
                     Just "subsup" -> LimSubSup
                     _             -> defaultLoc
          grow = fromMaybe False (nPr >>= onOffChild NsM "grow")
          subHide = fromMaybe False (nPr >>= onOffChild NsM "subHide")
          supHide = fromMaybe False (nPr >>= onOffChild NsM "supHide")
      sub <- parseArg env False d (child NsM "sub" el)
      sup <- parseArg env False d (child NsM "sup" el)
      base <- parseArg env False d (child NsM "e" el)
      return [MNary ch limLoc subHide supHide grow sub sup base]

  -- Delimiter: m:d
  | elIs NsM "d" el = do
      let dPr = child NsM "dPr" el
          begChr = parseDelimChr '(' (dPr >>= child NsM "begChr")
          sepChr = parseDelimChr '|' (dPr >>= child NsM "sepChr")
          endChr = parseDelimChr ')' (dPr >>= child NsM "endChr")
          grow = fromMaybe True (dPr >>= onOffChild NsM "grow")
          isMatch = fmap (T.toLower . T.strip) (dPr >>= childVal NsM "shp") == Just "match"
          esAll = children NsM "e" el
      if length esAll > maxDelimElems
        then addNote "delimiter elements capped"
        else return ()
      es <- mapMWhileParseBudget (\e -> parseSeq env False (d - 1) (childElems e)) (take maxDelimElems esAll)
      return [if isMatch
                then MDelimShp begChr sepChr endChr grow True es
                else MDelim begChr sepChr endChr grow es]

  -- Matrix: m:m
  | elIs NsM "m" el = do
      let mPr = child NsM "mPr" el
          aligns = parseMatrixCols mPr
          plcHide = fromMaybe False (mPr >>= onOffChild NsM "plcHide")
          baseEm = halfPtsT (max 2 (min 3276 (rpSizeHp (meBase env))))
          rGap = parseMatrixRowGap baseEm mPr
          cGap = parseMatrixColGap baseEm mPr
          mrsAll = children NsM "mr" el
      if length mrsAll > maxMatrixRows
        then addNote "matrix rows capped"
        else return ()
      rows <- mapMWhileParseBudget (parseMatrixRow env (d - 1)) (take maxMatrixRows mrsAll)
      return [if rGap == 0 && cGap == 0
                then MMatrix aligns plcHide rows
                else MMatrixSp aligns plcHide rGap cGap rows]

  -- Equation array: m:eqArr
  | elIs NsM "eqArr" el = do
      let esAll = children NsM "e" el
      if length esAll > maxEqArrRows
        then addNote "equation array rows capped"
        else return ()
      rows <- mapMWhileParseBudget (\e -> parseSeq env True (d - 1) (childElems e)) (take maxEqArrRows esAll)
      return [MEqArr rows]

  -- Accent: m:acc
  | elIs NsM "acc" el = do
      let aPr = child NsM "accPr" el
          ch = firstCharOr '\x0302' (aPr >>= childVal NsM "chr")
      base <- parseArg env False d (child NsM "e" el)
      return [MAcc ch base]

  -- Over/under bar: m:bar
  | elIs NsM "bar" el = do
      let bPr = child NsM "barPr" el
          pos = parseVPos MvTop (bPr >>= childVal NsM "pos")
      base <- parseArg env False d (child NsM "e" el)
      return [MBar pos base]

  -- Border box: m:borderBox
  | elIs NsM "borderBox" el = do
      let bPr = child NsM "borderBoxPr" el
          flag nm = fromMaybe False (bPr >>= onOffChild NsM nm)
          props = BorderBoxProps
            { mbxHideTop    = flag "hideTop"
            , mbxHideBottom = flag "hideBot"
            , mbxHideLeft   = flag "hideLeft"
            , mbxHideRight  = flag "hideRight"
            , mbxStrikeH    = flag "strikeH"
            , mbxStrikeV    = flag "strikeV"
            , mbxStrikeBLTR = flag "strikeBLTR"
            , mbxStrikeTLBR = flag "strikeTLBR"
            }
      base <- parseArg env False d (child NsM "e" el)
      return [MBorderBox props base]

  -- Box: m:box
  | elIs NsM "box" el = do
      base <- parseArg env False d (child NsM "e" el)
      return [MBox base]

  -- Function application: m:func
  | elIs NsM "func" el = do
      fname <- parseArg env False d (child NsM "fName" el)
      arg <- parseArg env False d (child NsM "e" el)
      return [MFunc fname arg]

  -- Lower limit: m:limLow
  | elIs NsM "limLow" el = do
      base <- parseArg env False d (child NsM "e" el)
      lim <- parseArg env False d (child NsM "lim" el)
      return [MLimLow base lim]

  -- Upper limit: m:limUpp
  | elIs NsM "limUpp" el = do
      base <- parseArg env False d (child NsM "e" el)
      lim <- parseArg env False d (child NsM "lim" el)
      return [MLimUpp base lim]

  -- Group character (over/underbrace): m:groupChr
  | elIs NsM "groupChr" el = do
      let gPr = child NsM "groupChrPr" el
          pos = parseVPos MvBottom (gPr >>= childVal NsM "pos")
          defChr = case pos of MvTop -> '\x23de'; MvBottom -> '\x23df'
          ch = firstCharOr defChr (gPr >>= childVal NsM "chr")
          defJc = case pos of MvTop -> MvBottom; MvBottom -> MvTop
          vJc = parseVPos defJc (gPr >>= childVal NsM "vertJc")
      base <- parseArg env False d (child NsM "e" el)
      return [if vJc == defJc
                then MGroupChr ch pos base
                else MGroupChrJc ch pos vJc base]

  -- Phantom: m:phant
  | elIs NsM "phant" el = do
      let pPr = child NsM "phantPr" el
          shown = fromMaybe True (pPr >>= onOffChild NsM "show")
          zWid  = fromMaybe False (pPr >>= onOffChild NsM "zeroWid")
          zAsc  = fromMaybe False (pPr >>= onOffChild NsM "zeroAsc")
          zDesc = fromMaybe False (pPr >>= onOffChild NsM "zeroDesc")
      base <- parseArg env False d (child NsM "e" el)
      return [if not zAsc && not zDesc
                then MPhantom shown zWid base
                else MPhantomEx shown zWid zAsc zDesc base]

  -- Ignored property / hidden / metadata elements
  | elIs NsW "del" el || elIs NsW "moveFrom" el
    || elIs NsM "ctrlPr" el || elIs NsM "argPr" el || elIs NsM "oMathParaPr" el
    || elIs NsW "bookmarkStart" el || elIs NsW "bookmarkEnd" el
    || elIs NsW "proofErr" el || elIs NsW "pPr" el || elIs NsW "rPr" el =
      return []

  -- Transparent Word/OMML wrappers
  | elIs NsW "ins" el || elIs NsW "moveTo" el || elIs NsW "hyperlink" el
    || elIs NsW "smartTag" el || elIs NsW "sdtContent" el
    || elIs NsM "e" el || elIs NsM "oMath" el =
      parseSeq env inEq (d - 1) (childElems el)
  | elIs NsW "sdt" el =
      parseArg env inEq d (child NsW "sdtContent" el)

  -- Plain Word run inside OMML (rare, treat as m:nor text)
  | elIs NsW "r" el = do
      let wRp = maybe (meBase env) (meRunProps env (meBase env)) (child NsW "rPr" el)
          st = MathStyle MsRoman (rpBold wRp) (rpItalic wRp) True True False (rpColor wRp) (Just wRp)
      txt <- takeRunChunks [ textOf t | t <- childElems el, elIs NsW "t" t ]
      return [ MRun st txt | not (T.null txt) ]

  -- Unknown OMML element: descend into any m:e children and record a note
  | otherwise = do
      let es = children NsM "e" el
      if null es
        then return []
        else do
          addNote "unsupported math construct simplified"
          concat <$> mapM (\e -> parseSeq env inEq (d - 1) (childElems e)) es

parseMatrixRow :: MathParseEnv -> Int -> Element -> PM [[MathNode]]
parseMatrixRow env d mr = do
  let esAll = children NsM "e" mr
  if length esAll > maxMatrixCols
    then addNote "matrix columns capped"
    else return ()
  mapMWhileParseBudget (\e -> parseSeq env False (d - 1) (childElems e)) (take maxMatrixCols esAll)

parseRun :: MathParseEnv -> Bool -> Element -> PM [MathNode]
parseRun env inEq el = do
  let mPr = child NsM "rPr" el
      wPr = child NsW "rPr" el
      nor = fromMaybe False (mPr >>= onOffChild NsM "nor")
      lit = fromMaybe False (mPr >>= onOffChild NsM "lit")
      aln = fromMaybe False (mPr >>= onOffChild NsM "aln")
      scr = parseMathScript (mPr >>= childVal NsM "scr")
      defItalic = scr == MsRoman
      (bold, italic, explicit) = case fmap (T.toLower . T.strip) (mPr >>= childVal NsM "sty") of
        Just "p"  -> (False, False, True)
        Just "b"  -> (True, False, True)
        Just "i"  -> (False, True, True)
        Just "bi" -> (True, True, True)
        _         -> (False, defItalic, False)
      resolvedW = fmap (meRunProps env (meBase env)) wPr
      st | nor =
             let rp = fromMaybe (meBase env) resolvedW
             in MathStyle scr (rpBold rp) (rpItalic rp) True True lit (rpColor rp) (Just rp)
         | otherwise =
             let col = resolvedW >>= rpColor
             in MathStyle scr bold italic explicit False lit col Nothing
      chunks = [ runChildText c | c <- childElems el ]
  txt <- takeRunChunks chunks
  let prefix = [ MAlign | aln && inEq ]
      body | T.null txt = []
           | inEq && not nor && T.any (== '&') txt = splitAlign st txt
           | otherwise = [MRun st txt]
  return (prefix ++ body)
  where
    runChildText c
      | elIs NsM "t" c || elIs NsW "t" c = textOf c
      | elIs NsW "tab" c = " "
      | otherwise = T.empty
    splitAlign st t =
      let parts = T.splitOn "&" t
          emit _ [] = []
          emit _ [p] = [ MRun st (T.copy p) | not (T.null p) ]
          emit !k (p : ps)
            | k >= maxMatrixCols =
                let rest = T.intercalate "&" (p : ps)
                in [ MRun st (T.copy rest) | not (T.null rest) ]
            | otherwise =
                (if T.null p then [] else [MRun st (T.copy p)]) ++ (MAlign : emit (k + 1) ps)
      in emit (0 :: Int) parts

parseMathScript :: Maybe T.Text -> MathScript
parseMathScript mv = case fmap (T.toLower . T.strip) mv of
  Just "script"        -> MsScript
  Just "fraktur"       -> MsFraktur
  Just "double-struck" -> MsDoubleStruck
  Just "sans-serif"    -> MsSansSerif
  Just "monospace"     -> MsMonospace
  _                    -> MsRoman

parseFracType :: Maybe T.Text -> FracType
parseFracType mv = case fmap (T.toLower . T.strip) mv of
  Just "skw"   -> FracSkewed
  Just "lin"   -> FracLinear
  Just "nobar" -> FracNoBar
  _            -> FracBar

parseVPos :: MathVPos -> Maybe T.Text -> MathVPos
parseVPos def mv = case fmap (T.toLower . T.strip) mv of
  Just "top" -> MvTop
  Just "bot" -> MvBottom
  _          -> def

firstCharOr :: Char -> Maybe T.Text -> Char
firstCharOr def mv = case mv >>= T.uncons of
  Just (c, _) -> c
  Nothing     -> def

-- | Absent delimiter property element means default char; present element with
-- empty @val@ means no delimiter ('Nothing').
parseDelimChr :: Char -> Maybe Element -> Maybe Char
parseDelimChr def Nothing = Just def
parseDelimChr _ (Just el) = case valOf el >>= T.uncons of
  Just (c, _) -> Just c
  Nothing     -> Nothing

parseMatrixCols :: Maybe Element -> [Align]
parseMatrixCols Nothing = []
parseMatrixCols (Just mPr) = case child NsM "mcs" mPr of
  Nothing -> []
  Just mcs -> take maxMatrixCols (concatMap expandMc (children NsM "mc" mcs))
  where
    expandMc mc =
      let pr = child NsM "mcPr" mc
          cnt = max 1 (min maxMatrixCols (fromMaybe 1 (pr >>= childVal NsM "count" >>= readInt)))
          jc = case fmap (T.toLower . T.strip) (pr >>= childVal NsM "mcJc") of
                 Just "left"  -> AlLeft
                 Just "right" -> AlRight
                 _            -> AlCenter
      in replicate cnt jc

parseMatrixRowGap :: Twip64 -> Maybe Element -> Twip64
parseMatrixRowGap _ Nothing = 0
parseMatrixRowGap em (Just mPr) =
  let rule = fromMaybe 0 (childVal NsM "rSpRule" mPr >>= readInt)
      val  = max 0 (fromMaybe 0 (childVal NsM "rSp" mPr >>= readInt))
  in clampGap $ case rule of
       1 -> (em * 3) `div` 8
       2 -> (em * 3) `div` 4
       3 -> twipsT val
       4 -> (em * fromIntegral (min 20 val)) `div` 4
       _ -> 0

parseMatrixColGap :: Twip64 -> Maybe Element -> Twip64
parseMatrixColGap _ Nothing = 0
parseMatrixColGap em (Just mPr) =
  let rule = fromMaybe 0 (childVal NsM "cGpRule" mPr >>= readInt)
      val  = max 0 (fromMaybe 0 (childVal NsM "cGp" mPr >>= readInt))
      csp  = max 0 (fromMaybe 0 (childVal NsM "cSp" mPr >>= readInt))
  in clampGap $ case rule of
       1 -> (em * 3) `div` 2
       2 -> em * 2
       3 -> twipsT val
       4 -> (em * fromIntegral (min 20 val)) `div` 2
       _ | csp > 0 -> twipsT csp
         | otherwise -> 0

clampGap :: Twip64 -> Twip64
clampGap = max 0 . min (ptsT 144)

isIntegralChar :: Char -> Bool
isIntegralChar c = c >= '\x222b' && c <= '\x2233'

------------------------------------------------------------------------------
-- TeX Styles and Appendix G Metrics

-- | TeX math layout styles (including cramped variants).
data TeXStyle
  = StDisplay
  | StDisplayCramp
  | StText
  | StTextCramp
  | StScript
  | StScriptCramp
  | StScriptScript
  | StScriptScriptCramp
  deriving (Eq, Show)

cramp :: TeXStyle -> TeXStyle
cramp s = case s of
  StDisplay           -> StDisplayCramp
  StText              -> StTextCramp
  StScript            -> StScriptCramp
  StScriptScript      -> StScriptScriptCramp
  _                   -> s

isCramped :: TeXStyle -> Bool
isCramped s = case s of
  StDisplayCramp      -> True
  StTextCramp         -> True
  StScriptCramp       -> True
  StScriptScriptCramp -> True
  _                   -> False

isDisplayStyle :: TeXStyle -> Bool
isDisplayStyle StDisplay = True
isDisplayStyle StDisplayCramp = True
isDisplayStyle _ = False

isScriptStyle :: TeXStyle -> Bool
isScriptStyle s = case s of
  StScript            -> True
  StScriptCramp       -> True
  StScriptScript      -> True
  StScriptScriptCramp -> True
  _                   -> False

fracNumStyle :: TeXStyle -> TeXStyle
fracNumStyle s = case s of
  StDisplay           -> StText
  StDisplayCramp      -> StTextCramp
  StText              -> StScript
  StTextCramp         -> StScriptCramp
  StScript            -> StScriptScript
  StScriptCramp       -> StScriptScriptCramp
  StScriptScript      -> StScriptScript
  StScriptScriptCramp -> StScriptScriptCramp

fracDenStyle :: TeXStyle -> TeXStyle
fracDenStyle = cramp . fracNumStyle

supStyle :: TeXStyle -> TeXStyle
supStyle s = case s of
  StDisplay           -> StScript
  StText              -> StScript
  StDisplayCramp      -> StScriptCramp
  StTextCramp         -> StScriptCramp
  StScript            -> StScriptScript
  StScriptScript      -> StScriptScript
  StScriptCramp       -> StScriptScriptCramp
  StScriptScriptCramp -> StScriptScriptCramp

subStyle :: TeXStyle -> TeXStyle
subStyle = cramp . supStyle

matrixCellStyle :: TeXStyle -> TeXStyle
matrixCellStyle StDisplay = StText
matrixCellStyle StDisplayCramp = StTextCramp
matrixCellStyle s = s

styleScale :: TeXStyle -> Double
styleScale s = case s of
  StDisplay           -> 1.0
  StDisplayCramp      -> 1.0
  StText              -> 1.0
  StTextCramp         -> 1.0
  StScript            -> 0.7
  StScriptCramp       -> 0.7
  StScriptScript      -> 0.5
  StScriptScriptCramp -> 0.5

styleSizeHp :: Int -> TeXStyle -> Int
styleSizeHp baseHp st =
  let b = max 2 (min 3276 baseHp)
  in max 2 (min 3276 (round (fromIntegral b * styleScale st)))

-- | TeXbook Appendix G parameters for one style and base run properties.
data MathMetrics = MathMetrics
  { mmEm             :: !Twip64
  , mmAxis           :: !Twip64  -- ^ Math axis height above baseline.
  , mmXHeight        :: !Twip64  -- ^ Font x-height above baseline.
  , mmRuleThick      :: !Twip64  -- ^ Default rule thickness (xi_8).
  , mmNumShiftUp     :: !Twip64  -- ^ Minimum fraction numerator baseline shift up.
  , mmDenShiftDown   :: !Twip64  -- ^ Minimum fraction denominator baseline shift down.
  , mmNumGapMin      :: !Twip64  -- ^ Minimum gap between numerator bottom and bar top.
  , mmDenGapMin      :: !Twip64  -- ^ Minimum gap between bar bottom and denominator top.
  , mmSupShiftUp     :: !Twip64  -- ^ Default superscript baseline shift up.
  , mmSubShiftAlone  :: !Twip64  -- ^ Default subscript shift down (alone).
  , mmSubShiftWithSup :: !Twip64 -- ^ Default subscript shift down (with superscript).
  , mmSupDrop        :: !Twip64  -- ^ Superscript drop for tall bases.
  , mmSubDrop        :: !Twip64  -- ^ Subscript drop for tall bases.
  , mmSupBotMin      :: !Twip64  -- ^ Minimum height of superscript bottom above baseline.
  , mmSubTopMax      :: !Twip64  -- ^ Maximum height of subscript top above baseline.
  , mmThinMu         :: !Twip64  -- ^ 3 mu = 3/18 em.
  , mmMedMu          :: !Twip64  -- ^ 4 mu = 4/18 em.
  , mmThickMu        :: !Twip64  -- ^ 5 mu = 5/18 em.
  } deriving (Eq, Show)

-- | Compute TeX-style math parameters from the font size, using 'tkGlyphBox'
-- on the minus sign (@U+2212@ / @'-'@) for the math axis height and on @'x'@
-- for the x-height where available.
mathMetrics :: TextKit -> RunProps -> TeXStyle -> MathMetrics
mathMetrics kit baseRp st =
  let rp = baseRp { rpSizeHp = styleSizeHp (rpSizeHp baseRp) st, rpBold = False, rpItalic = False }
      em = halfPtsT (rpSizeHp rp)
      emPt = twip64ToPt em
      fEm f = ptToTwip64 (f * emPt)
      -- Axis height from minus sign glyph box where finite and plausible.
      axisFrom c = case tkGlyphBox kit rp c of
        Just (Rect _ y0 _ y1)
          | isFinite y0 && isFinite y1 && y1 >= y0 ->
              let a = negate ((y0 + y1) / 2)
              in if a >= 0.10 * emPt && a <= 0.55 * emPt
                   then Just (ptToTwip64 a)
                   else Nothing
        _ -> Nothing
      axis = case axisFrom '\x2212' of
        Just a -> a
        Nothing -> fromMaybe (fEm 0.25) (axisFrom '-')
      xh = case tkGlyphBox kit rp 'x' of
        Just (Rect _ y0 _ y1)
          | isFinite y0 && isFinite y1 && y1 >= y0 ->
              let h = negate y0
              in if h >= 0.25 * emPt && h <= 0.70 * emPt
                   then ptToTwip64 h
                   else fEm 0.45
        _ -> fEm 0.45
      ruleT = max (ptToTwip64 0.35) (fEm 0.055)
      disp = isDisplayStyle st
      cr = isCramped st
      numShift = if disp then fEm 0.677 else fEm 0.394
      denShift = if disp then fEm 0.686 else fEm 0.345
      numGap   = if disp then ruleT * 3 else (ruleT * 3) `div` 2
      denGap   = if disp then ruleT * 3 else (ruleT * 3) `div` 2
      supShift | cr        = fEm 0.289
               | disp      = fEm 0.413
               | otherwise = fEm 0.363
      subAlone = fEm 0.150
      subWith  = fEm 0.247
      supDrop  = fEm 0.386
      subDrop  = fEm 0.050
      supBotMin = xh `div` 4
      subTopMax = (xh * 4) `div` 5
      thinMu  = em `div` 6
      medMu   = (em * 2) `div` 9
      thickMu = (em * 5) `div` 18
  in MathMetrics
       { mmEm = em, mmAxis = axis, mmXHeight = xh, mmRuleThick = ruleT
       , mmNumShiftUp = numShift, mmDenShiftDown = denShift
       , mmNumGapMin = numGap, mmDenGapMin = denGap
       , mmSupShiftUp = supShift, mmSubShiftAlone = subAlone
       , mmSubShiftWithSup = subWith, mmSupDrop = supDrop, mmSubDrop = subDrop
       , mmSupBotMin = supBotMin, mmSubTopMax = subTopMax
       , mmThinMu = thinMu, mmMedMu = medMu, mmThickMu = thickMu
       }

isFinite :: Double -> Bool
isFinite x = not (isNaN x || isInfinite x)

------------------------------------------------------------------------------
-- TeX Atom Classes and Inter-Atom Spacing

data AtomCls
  = AOrd
  | AOp
  | ABin
  | ARel
  | AOpen
  | AClose
  | APunct
  | AInner
  | ANone
  deriving (Eq, Show)

classifyChar :: Char -> AtomCls
classifyChar c
  | c `elem` ("+-−±∓×÷·⋅∗∘∙⊕⊖⊗⊘⊙∧∨∩∪∖△▽†‡⨿" :: String) = ABin
  | c `elem` ("=<>≤≥≠≈≡≢∼≃≅∝≪≫∈∉∋⊂⊃⊆⊇⊄⊅≺≻⪯⪰⊥∥⊢⊣⊨∣→←↔⇒⇐⇔↦⟶⟵⟷⟹⟸⟺≔≕≜:" :: String) = ARel
  | c `elem` ("([{⟨〈⌈⌊⟦⟪" :: String) = AOpen
  | c `elem` (")]}⟩〉⌉⌋⟧⟫" :: String) = AClose
  | c == ',' || c == ';' = APunct
  | c `elem` ("∑∏∐∫∬∭∮∯∰⋃⋂⋁⋀⨁⨂⨀" :: String) = AOp
  | otherwise = AOrd

-- | TeXbook Chapter 18 spacing table. Medium and thick spaces collapse to 0
-- in script and scriptscript styles.
atomSpace :: MathMetrics -> TeXStyle -> AtomCls -> AtomCls -> Twip64
atomSpace mm st l r
  | l == ANone || r == ANone = 0
  | otherwise =
      let sc = isScriptStyle st
          thin  = mmThinMu mm
          thinS = if sc then 0 else mmThinMu mm
          medS  = if sc then 0 else mmMedMu mm
          thkS  = if sc then 0 else mmThickMu mm
      in case (l, r) of
           (AOrd, AOp)      -> thin
           (AOrd, ABin)     -> medS
           (AOrd, ARel)     -> thkS
           (AOrd, AInner)   -> thinS
           (AOp, AOrd)      -> thin
           (AOp, AOp)       -> thin
           (AOp, ARel)      -> thkS
           (AOp, AInner)    -> thinS
           (ABin, AOrd)     -> medS
           (ABin, AOp)      -> medS
           (ABin, AOpen)    -> medS
           (ABin, AInner)   -> medS
           (ARel, AOrd)     -> thkS
           (ARel, AOp)      -> thkS
           (ARel, AOpen)    -> thkS
           (ARel, AInner)   -> thkS
           (AClose, AOp)    -> thin
           (AClose, ABin)   -> medS
           (AClose, ARel)   -> thkS
           (AClose, AInner) -> thinS
           (APunct, AOrd)   -> thinS
           (APunct, AOp)    -> thinS
           (APunct, ARel)   -> thinS
           (APunct, AOpen)  -> thinS
           (APunct, AClose) -> thinS
           (APunct, APunct) -> thinS
           (APunct, AInner) -> thinS
           (AInner, AOrd)   -> thinS
           (AInner, AOp)    -> thin
           (AInner, ABin)   -> medS
           (AInner, ARel)   -> thkS
           (AInner, AOpen)  -> thinS
           (AInner, APunct) -> thinS
           (AInner, AInner) -> thinS
           _                -> 0

-- | Resolve binary vs unary operators in a row (TeXbook Appendix G Rules 5-6).
resolveUnary :: [MathBox] -> [MathBox]
resolveUnary = go Nothing
  where
    go _ [] = []
    go prev (b : bs) =
      let nextCls = case bs of
                      (n : _) -> Just (mbFirstAtom n)
                      []      -> Nothing
          becomesOrd =
            mbFirstAtom b == ABin && mbLastAtom b == ABin
            && (prev `elem` [Nothing, Just ABin, Just AOp, Just ARel, Just AOpen, Just APunct]
                || nextCls `elem` [Nothing, Just ARel, Just AClose, Just APunct])
          b' = if becomesOrd then b { mbFirstAtom = AOrd, mbLastAtom = AOrd } else b
      in b' : go (Just (mbLastAtom b')) bs

------------------------------------------------------------------------------
-- Unicode Mathematical Alphanumeric Symbols

-- | Map an ASCII letter, digit, or Greek letter to its Unicode Mathematical
-- Alphanumeric Symbol (handling the BMP Letterlike Symbols holes).
mathAlphaChar :: MathScript -> Bool -> Bool -> Char -> Maybe Char
mathAlphaChar scr bold italic c = case scr of
  MsRoman -> case (bold, italic) of
    (False, False) -> Nothing
    (True, False)
      | isUpLatin c  -> Just (chr (0x1d400 + ord c - ord 'A'))
      | isLoLatin c  -> Just (chr (0x1d41a + ord c - ord 'a'))
      | isDigitC c   -> Just (chr (0x1d7ce + ord c - ord '0'))
      | isUpGreek c  -> Just (chr (0x1d6a8 + ord c - 0x0391))
      | isLoGreek c  -> Just (chr (0x1d6c2 + ord c - 0x03b1))
      | otherwise    -> Nothing
    (False, True)
      | isUpLatin c  -> Just (chr (0x1d434 + ord c - ord 'A'))
      | c == 'h'     -> Just '\x210e'
      | isLoLatin c  -> Just (chr (0x1d44e + ord c - ord 'a'))
      | isUpGreek c  -> Just (chr (0x1d6e2 + ord c - 0x0391))
      | isLoGreek c  -> Just (chr (0x1d6fc + ord c - 0x03b1))
      | otherwise    -> Nothing
    (True, True)
      | isUpLatin c  -> Just (chr (0x1d468 + ord c - ord 'A'))
      | isLoLatin c  -> Just (chr (0x1d482 + ord c - ord 'a'))
      | isUpGreek c  -> Just (chr (0x1d71c + ord c - 0x0391))
      | isLoGreek c  -> Just (chr (0x1d736 + ord c - 0x03b1))
      | otherwise    -> Nothing

  MsScript
    | bold ->
        if isUpLatin c then Just (chr (0x1d4d0 + ord c - ord 'A'))
        else if isLoLatin c then Just (chr (0x1d4ea + ord c - ord 'a'))
        else Nothing
    | otherwise -> case c of
        'B' -> Just '\x212c'; 'E' -> Just '\x2130'; 'F' -> Just '\x2131'
        'H' -> Just '\x210b'; 'I' -> Just '\x2110'; 'L' -> Just '\x2112'
        'M' -> Just '\x2133'; 'R' -> Just '\x211b'
        'e' -> Just '\x212f'; 'g' -> Just '\x210a'; 'o' -> Just '\x2134'
        _ | isUpLatin c -> Just (chr (0x1d49c + ord c - ord 'A'))
          | isLoLatin c -> Just (chr (0x1d4b6 + ord c - ord 'a'))
          | otherwise   -> Nothing

  MsFraktur
    | bold ->
        if isUpLatin c then Just (chr (0x1d56c + ord c - ord 'A'))
        else if isLoLatin c then Just (chr (0x1d586 + ord c - ord 'a'))
        else Nothing
    | otherwise -> case c of
        'C' -> Just '\x212d'; 'H' -> Just '\x210c'; 'I' -> Just '\x2111'
        'R' -> Just '\x211c'; 'Z' -> Just '\x2128'
        _ | isUpLatin c -> Just (chr (0x1d504 + ord c - ord 'A'))
          | isLoLatin c -> Just (chr (0x1d51e + ord c - ord 'a'))
          | otherwise   -> Nothing

  MsDoubleStruck -> case c of
    'C' -> Just '\x2102'; 'H' -> Just '\x210d'; 'N' -> Just '\x2115'
    'P' -> Just '\x2119'; 'Q' -> Just '\x211a'; 'R' -> Just '\x211d'
    'Z' -> Just '\x2124'
    _ | isUpLatin c -> Just (chr (0x1d538 + ord c - ord 'A'))
      | isLoLatin c -> Just (chr (0x1d552 + ord c - ord 'a'))
      | isDigitC c  -> Just (chr (0x1d7d8 + ord c - ord '0'))
      | otherwise   -> Nothing

  MsSansSerif -> case (bold, italic) of
    (False, False)
      | isUpLatin c -> Just (chr (0x1d5a0 + ord c - ord 'A'))
      | isLoLatin c -> Just (chr (0x1d5ba + ord c - ord 'a'))
      | isDigitC c  -> Just (chr (0x1d7e2 + ord c - ord '0'))
      | otherwise   -> Nothing
    (True, False)
      | isUpLatin c -> Just (chr (0x1d5d4 + ord c - ord 'A'))
      | isLoLatin c -> Just (chr (0x1d5ee + ord c - ord 'a'))
      | isDigitC c  -> Just (chr (0x1d7ec + ord c - ord '0'))
      | isUpGreek c -> Just (chr (0x1d756 + ord c - 0x0391))
      | isLoGreek c -> Just (chr (0x1d770 + ord c - 0x03b1))
      | otherwise   -> Nothing
    (False, True)
      | isUpLatin c -> Just (chr (0x1d608 + ord c - ord 'A'))
      | isLoLatin c -> Just (chr (0x1d622 + ord c - ord 'a'))
      | otherwise   -> Nothing
    (True, True)
      | isUpLatin c -> Just (chr (0x1d63c + ord c - ord 'A'))
      | isLoLatin c -> Just (chr (0x1d656 + ord c - ord 'a'))
      | isUpGreek c -> Just (chr (0x1d790 + ord c - 0x0391))
      | isLoGreek c -> Just (chr (0x1d7aa + ord c - 0x03b1))
      | otherwise   -> Nothing

  MsMonospace
    | isUpLatin c -> Just (chr (0x1d670 + ord c - ord 'A'))
    | isLoLatin c -> Just (chr (0x1d68a + ord c - ord 'a'))
    | isDigitC c  -> Just (chr (0x1d7f6 + ord c - ord '0'))
    | otherwise   -> Nothing
  where
    isUpLatin x = x >= 'A' && x <= 'Z'
    isLoLatin x = x >= 'a' && x <= 'z'
    isDigitC x  = x >= '0' && x <= '9'
    isUpGreek x = (x >= '\x0391' && x <= '\x03a1') || (x >= '\x03a3' && x <= '\x03a9')
    isLoGreek x = x >= '\x03b1' && x <= '\x03c9'

------------------------------------------------------------------------------
-- MathBox Layout Engine

-- | A typeset box in baseline-relative coordinates: left edge at @x = 0@,
-- baseline at @y = 0@, ascent upward (@mbAsc >= 0@), descent downward
-- (@mbDesc >= 0@). 'mbDraw' emits flat commands directly at final object-local
-- @(originX, baselineY)@ in points, avoiding nested 'CTransform' stacks.
data MathBox = MathBox
  { mbW          :: !Twip64
  , mbAsc        :: !Twip64
  , mbDesc       :: !Twip64
  , mbDraw       :: Double -> Double -> [Cmd] -> [Cmd]
  , mbFirstAtom  :: !AtomCls
  , mbLastAtom   :: !AtomCls
  , mbSingleChar :: !Bool
  , mbItalicEnd  :: !Bool
  }

mkBox :: Twip64 -> Twip64 -> Twip64 -> (Double -> Double -> [Cmd] -> [Cmd]) -> AtomCls -> Bool -> Bool -> MathBox
mkBox w a d dr cls sc it = MathBox w a d dr cls cls sc it

emptyBox :: MathBox
emptyBox = mkBox 0 0 0 (\_ _ acc -> acc) AOrd False False

data LayEnv = LayEnv
  { leKit        :: !TextKit
  , leBase       :: !RunProps
  , leColor      :: !Color
  , leJc         :: !MathJc
  , leInFuncName :: !Bool
  }

data LaySt = LaySt
  { lsFuel        :: !Int
  , lsGlyphBudget :: !Int
  , lsNotes       :: ![String]
  }

newtype LM a = LM { runLM :: LaySt -> (a, LaySt) }

instance Functor LM where
  fmap f (LM g) = LM $ \s -> let (a, !s') = g s in (f a, s')

instance Applicative LM where
  pure a = LM $ \s -> (a, s)
  LM ff <*> LM fa = LM $ \s ->
    let (f, !s1) = ff s
        (a, !s2) = fa s1
    in (f a, s2)

instance Monad LM where
  LM fa >>= k = LM $ \s ->
    let (a, !s1) = fa s
    in runLM (k a) s1

layNote :: String -> LM ()
layNote msg = LM $ \s -> ((), s { lsNotes = addNoteList msg (lsNotes s) })

spendLay :: LM Bool
spendLay = LM $ \s ->
  if lsFuel s <= 0
    then (False, s { lsNotes = addNoteList "equation layout budget reached" (lsNotes s) })
    else (True, s { lsFuel = lsFuel s - 1 })

hasLayFuel :: LM Bool
hasLayFuel = LM $ \s -> (lsFuel s > 0, s)

-- | Reserve up to @n@ glyphs from the equation's per-equation glyph budget.
-- Returns the number of glyphs granted (@0 <= granted <= n@) and records a
-- note when the budget is exhausted.
spendGlyphs :: Int -> LM Int
spendGlyphs n
  | n <= 0 = return 0
  | otherwise = LM $ \s ->
      let remG = lsGlyphBudget s
      in if n <= remG
           then (n, s { lsGlyphBudget = remG - n })
           else (remG, s { lsGlyphBudget = 0
                         , lsNotes = addNoteList "equation glyph budget reached" (lsNotes s) })

-- | Take as much of @t@ as fits in the equation's remaining glyph budget,
-- scanning at most the remaining budget characters and noting truncation.
takeGlyphText :: T.Text -> LM T.Text
takeGlyphText t
  | T.null t = return T.empty
  | otherwise = LM $ \s ->
      let remG = lsGlyphBudget s
      in if remG <= 0
           then (T.empty, s { lsNotes = addNoteList "equation glyph budget reached" (lsNotes s) })
           else
             let (pref, rest) = T.splitAt remG t
             in if T.null rest
                  then (pref, s { lsGlyphBudget = remG - T.length pref })
                  else (pref, s { lsGlyphBudget = 0
                                , lsNotes = addNoteList "equation glyph budget reached" (lsNotes s) })

-- | Typeset an equation.
--
-- The 'Twip64' is the width available (the column's, for a display
-- equation); display equations wider than @avail@ are broken at top-level
-- relations or binary operators when possible, and otherwise overflow with a
-- note. The result's 'orW', 'orH' and 'orBase' are all non-negative with
-- @orBase <= orH@; the commands are in object-local points with the box's
-- top-left at the origin. Total for every 'MathIR' and bounded by
-- 'maxMathDepth'.
layoutMath :: TextKit -> MathIR -> Twip64 -> ObjResult
layoutMath kit ma avail =
  let baseRp = maProps ma
      col = fromMaybe black (rpColor baseRp)
      env = LayEnv kit baseRp col (maJc ma) False
      st0 = if maDisplay ma then StDisplay else StText
      (root, finalSt) = runLM (layoutRoot env st0 (maDisplay ma) avail (maBody ma)) (LaySt maxMathNodes maxMathGlyphs [])
      w = max 0 (clampTwip64 (mbW root))
      asc = max 0 (clampTwip64 (mbAsc root))
      desc = max 0 (clampTwip64 (mbDesc root))
      h = max 0 (clampTwip64 (asc + desc))
      base = min h asc
      cmds = mbDraw root 0 (twip64ToPt base) []
  in ObjResult
       { orW = w
       , orH = h
       , orBase = base
       , orCmds = cmds
       , orNotes = nub (reverse (lsNotes finalSt))
       }

layoutRoot :: LayEnv -> TeXStyle -> Bool -> Twip64 -> [MathNode] -> LM MathBox
layoutRoot env st disp avail nodes = do
  atoms <- layoutAtoms env st maxMathDepth nodes
  let resolved = resolveUnary atoms
      mm = mathMetrics (leKit env) (leBase env) st
      singleLine = packRow mm st resolved
  if not disp || avail <= 0 || mbW singleLine <= avail
    then return singleLine
    else breakDisplayLine mm st avail resolved singleLine

-- | Break a wide display equation at top-level 'ARel' or 'ABin' atoms.
-- If no break keeps lines within @avail@, leave unbroken or report overflow.
breakDisplayLine :: MathMetrics -> TeXStyle -> Twip64 -> [MathBox] -> MathBox -> LM MathBox
breakDisplayLine mm st avail atoms singleLine =
  let indent = (mmEm mm * 3) `div` 2
      -- Group atoms into unbreakable chunks starting at ARel/ABin boundaries.
      chunks = splitBreakChunks atoms
  in case chunks of
       [] -> return singleLine
       [_] -> do
         layNote "equation overflows available width"
         return singleLine
       _ ->
         let linesAtoms = packChunks mm st avail indent chunks
             lineBoxes = case linesAtoms of
               [] -> [singleLine]
               (firstL : restLs) ->
                 packRow mm st firstL
                 : map (\l -> shiftHoriz indent (packRow mm st l)) restLs
             stacked = vStackLines mm lineBoxes
         in do
           if mbW stacked > avail
             then layNote "equation overflows available width"
             else return ()
           return stacked

splitBreakChunks :: [MathBox] -> [[MathBox]]
splitBreakChunks [] = []
splitBreakChunks (b : bs) = go [b] bs
  where
    go cur [] = [reverse cur]
    go cur (x : xs)
      | mbFirstAtom x == ARel || mbFirstAtom x == ABin = reverse cur : go [x] xs
      | otherwise = go (x : cur) xs

packChunks :: MathMetrics -> TeXStyle -> Twip64 -> Twip64 -> [[MathBox]] -> [[MathBox]]
packChunks _ _ _ _ [] = []
packChunks mm st avail indent (c0 : cs) =
  let b0 = packRow mm st c0
  in go True [c0] (mbW b0) (mbLastAtom b0) cs
  where
    go _ revCur _ _ [] = [concat (reverse revCur)]
    go isFirst revCur curW curLast (c : rest) =
      let lim = if isFirst then avail else max 1 (avail - indent)
          cb = packRow mm st c
          sp = atomSpace mm st curLast (mbFirstAtom cb)
          candW = clampTwip64 (clampTwip64 (curW + sp) + mbW cb)
      in if candW <= lim
           then go isFirst (c : revCur) candW (mbLastAtom cb) rest
           else concat (reverse revCur) : go False [c] (mbW cb) (mbLastAtom cb) rest

shiftHoriz :: Twip64 -> MathBox -> MathBox
shiftHoriz dx b =
  let dxPt = twip64ToPt dx
  in b { mbW = clampTwip64 (dx + mbW b)
       , mbDraw = \ox oy acc -> mbDraw b (ox + dxPt) oy acc
       }

vStackLines :: MathMetrics -> [MathBox] -> MathBox
vStackLines _ [] = emptyBox
vStackLines _ [b] = b
vStackLines mm bs =
  let gap = (mmEm mm * 7) `div` 20
      rowH b = mbAsc b + mbDesc b
      totalH = sum (map rowH bs) + fromIntegral (length bs - 1) * gap
      halfH = totalH `div` 2
      yTop = negate (mmAxis mm + halfH)
      w = maximum (0 : map mbW bs)
      placed = place yTop bs
      place _ [] = []
      place y (b : rest) =
        let baseY = y + mbAsc b
            nextY = baseY + mbDesc b + gap
        in (baseY, b) : place nextY rest
      draw ox oy acc = foldr (\(by, b) a -> mbDraw b ox (oy + twip64ToPt by) a) acc placed
      asc = max 0 (negate yTop)
      desc = max 0 (totalH - asc)
  in mkBox w asc desc draw AOrd False False

------------------------------------------------------------------------------
-- Row & Atom Layout

layoutRow :: LayEnv -> TeXStyle -> Int -> [MathNode] -> LM MathBox
layoutRow env st d nodes
  | d <= 0 = return emptyBox
  | otherwise = do
      atoms <- layoutAtoms env st d nodes
      let mm = mathMetrics (leKit env) (leBase env) st
      return (packRow mm st (resolveUnary atoms))

layoutAtoms :: LayEnv -> TeXStyle -> Int -> [MathNode] -> LM [MathBox]
layoutAtoms _ _ d _ | d <= 0 = return []
layoutAtoms env st d nodes = go [] nodes
  where
    go acc [] = return (concat (reverse acc))
    go acc (n : ns) = do
      ok <- spendLay
      if not ok
        then return (concat (reverse acc))
        else do
          bs <- layoutNodeBody env st d n
          go (bs : acc) ns

mapMWhileLayFuel :: (a -> LM b) -> [a] -> LM [b]
mapMWhileLayFuel f = go []
  where
    go acc [] = return (reverse acc)
    go acc (x : xs) = do
      ok <- hasLayFuel
      if not ok
        then return (reverse acc)
        else do
          y <- f x
          go (y : acc) xs

packRow :: MathMetrics -> TeXStyle -> [MathBox] -> MathBox
packRow _ _ [] = emptyBox
packRow _ _ [b] = b
packRow mm st bs =
  let placed = go 0 Nothing bs
      go _ _ [] = []
      go !x prev (b : rest) =
        let sp = maybe 0 (\p -> atomSpace mm st p (mbFirstAtom b)) prev
            x' = clampTwip64 (x + sp)
        in (x', b) : go (clampTwip64 (x' + mbW b)) (Just (mbLastAtom b)) rest
      w = case placed of
            [] -> 0
            _  -> let (lx, lb) = last placed in clampTwip64 (lx + mbW lb)
      asc = maximum (0 : map (mbAsc . snd) placed)
      desc = maximum (0 : map (mbDesc . snd) placed)
      draw ox oy acc =
        foldr (\(dx, b) a -> mbDraw b (ox + twip64ToPt dx) oy a) acc placed
      firstAtom = mbFirstAtom (snd (head placed))
      lastAtom = mbLastAtom (snd (last placed))
      lastIt = mbItalicEnd (snd (last placed))
  in MathBox w asc desc draw firstAtom lastAtom False lastIt

------------------------------------------------------------------------------
-- Node Dispatch

layoutNodeBody :: LayEnv -> TeXStyle -> Int -> MathNode -> LM [MathBox]
layoutNodeBody env st d node = case node of
  MAlign -> return []

  MRun mst txt -> layoutRun env st mst txt

  MFrac ft num den -> (:[]) <$> layoutFrac env st (d - 1) ft num den

  MRad degHide deg base -> (:[]) <$> layoutRad env st (d - 1) degHide deg base

  MSup base sup -> (:[]) <$> layoutScripts env st (d - 1) base Nothing (Just sup)

  MSub base sub -> (:[]) <$> layoutScripts env st (d - 1) base (Just sub) Nothing

  MSubSup base sub sup -> (:[]) <$> layoutScripts env st (d - 1) base (Just sub) (Just sup)

  MPre preSub preSup base -> (:[]) <$> layoutPreScripts env st (d - 1) preSub preSup base

  MNary ch limLoc subH supH grow sub sup base ->
    (:[]) <$> layoutNary env st (d - 1) ch limLoc subH supH grow sub sup base

  MDelim o sep cl grow es ->
    (:[]) <$> layoutDelim env st (d - 1) o sep cl grow False es

  MDelimShp o sep cl grow isMatch es ->
    (:[]) <$> layoutDelim env st (d - 1) o sep cl grow isMatch es

  MMatrix aligns plcHide rows ->
    (:[]) <$> layoutMatrix env st (d - 1) aligns plcHide 0 0 rows

  MMatrixSp aligns plcHide rGap cGap rows ->
    (:[]) <$> layoutMatrix env st (d - 1) aligns plcHide rGap cGap rows

  MEqArr rows ->
    (:[]) <$> layoutEqArr env st (d - 1) rows

  MAcc ch base ->
    (:[]) <$> layoutAcc env st (d - 1) ch base

  MBar pos base ->
    (:[]) <$> layoutBar env st (d - 1) pos base

  MBorderBox props base ->
    (:[]) <$> layoutBorderBox env st (d - 1) props base

  MBox content -> do
    b <- layoutRow env st (d - 1) content
    return [b { mbFirstAtom = AOrd, mbLastAtom = AOrd }]

  MFunc fname arg ->
    (:[]) <$> layoutFunc env st (d - 1) fname arg

  MLimLow base lim ->
    (:[]) <$> layoutLim env st (d - 1) MvBottom base lim

  MLimUpp base lim ->
    (:[]) <$> layoutLim env st (d - 1) MvTop base lim

  MGroupChr ch pos content ->
    let defJc = case pos of MvTop -> MvBottom; MvBottom -> MvTop
    in (:[]) <$> layoutGroupChr env st (d - 1) ch pos defJc content

  MGroupChrJc ch pos vJc content ->
    (:[]) <$> layoutGroupChr env st (d - 1) ch pos vJc content

  MPhantom shown zWid content ->
    (:[]) <$> layoutPhantom env st (d - 1) shown zWid False False content

  MPhantomEx shown zWid zAsc zDesc content ->
    (:[]) <$> layoutPhantom env st (d - 1) shown zWid zAsc zDesc content

------------------------------------------------------------------------------
-- Math Runs (m:r)

layoutRun :: LayEnv -> TeXStyle -> MathStyle -> T.Text -> LM [MathBox]
layoutRun env st mst txt0
  | T.null txt0 = return []
  | otherwise = do
      let (pref, rest) = T.splitAt maxMathRunChars txt0
      txt1 <- if T.null rest
                then return pref
                else layNote "math run text capped" >> return pref
      let kit = leKit env
      if msNormal mst
        then do
          txt <- takeGlyphText txt1
          if T.null txt
            then return []
            else do
              let rp0 = fromMaybe (leBase env) (msProps mst)
                  rp = rp0 { rpSizeHp = styleSizeHp (rpSizeHp rp0) st }
              return [measureTextBox kit rp txt ANone False False]
        else if msLit mst
          then do
            txt <- takeGlyphText txt1
            if T.null txt
              then return []
              else do
                let rp = runPropsFor env st mst (msBold mst) (if msExplicit mst then msItalic mst else False)
                return [measureTextBox kit rp txt ANone (T.length txt == 1) False]
          else do
            let trimmed = stripMathOpSpaces txt1
            txt <- takeGlyphText trimmed
            if T.null txt
              then return []
              else do
                let chars = T.unpack txt
                    atoms = map (makeCharAtom env st mst) chars
                return (mergeOrdAtoms kit atoms)

-- | Strip whitespace adjacent to math operators/relations/punctuation or at
-- run edges in non-normal math runs (e.g. @" = "@ -> @"="@), while keeping
-- single spaces between ordinary letters.
stripMathOpSpaces :: T.Text -> T.Text
stripMathOpSpaces t = T.pack (go False (T.unpack t))
  where
    go _ [] = []
    go prevOrd (c : cs)
      | isSpace c =
          case dropWhile isSpace cs of
            [] -> []
            (n : _)
              | prevOrd && isWordChar n -> ' ' : go False (dropWhile isSpace cs)
              | otherwise -> go False (dropWhile isSpace cs)
      | otherwise = c : go (isWordChar c) cs
    isWordChar c = classifyChar c == AOrd && not (isSpace c)

data StyledChar = StyledChar
  { scRp     :: !RunProps
  , scChar   :: !Char
  , scAtom   :: !AtomCls
  , scItalic :: !Bool
  }

makeCharAtom :: LayEnv -> TeXStyle -> MathStyle -> Char -> StyledChar
makeCharAtom env st mst c0 =
  let kit = leKit env
      cls = classifyChar c0
      rpUpright = runPropsFor env st mst False False
      -- Replace ASCII hyphen-minus with Unicode minus sign when font has it.
      c1 = if c0 == '-' && isJust (tkGlyphBox kit rpUpright '\x2212')
             then '\x2212'
             else c0
      -- Decide effective italic for this character.
      effItalic
        | msExplicit mst = msItalic mst
        | leInFuncName env = False
        | otherwise = msItalic mst && isAutoItalicChar c1
      effBold = msBold mst
      -- Try Unicode Mathematical Alphanumeric Symbol in the upright math face
      -- so single-face OpenType math fonts render true math italics/bold/etc.
      mAlpha = mathAlphaChar (msScript mst) effBold effItalic c1
      (finalRp, finalChar) = case mAlpha of
        Just mc | isJust (tkGlyphBox kit rpUpright mc) -> (rpUpright, mc)
        _ -> (runPropsFor env st mst effBold effItalic, c1)
  in StyledChar finalRp finalChar cls effItalic

isAutoItalicChar :: Char -> Bool
isAutoItalicChar c =
  (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z')
  || (c >= '\x03b1' && c <= '\x03c9')
  || c `elem` ("\x03d1\x03d5\x03d6\x03f0\x03f1\x03f5" :: String)

runPropsFor :: LayEnv -> TeXStyle -> MathStyle -> Bool -> Bool -> RunProps
runPropsFor env st mst bold italic =
  let b = leBase env
      col = case msColor mst of
              Just c  -> Just c
              Nothing -> rpColor b
  in b { rpSizeHp = styleSizeHp (rpSizeHp b) st
       , rpBold   = bold
       , rpItalic = italic
       , rpColor  = col
       }

-- | Group adjacent 'AOrd' characters sharing identical 'RunProps' into a
-- single draw call while keeping operators, relations, delimiters and
-- punctuation as individual atoms for TeX spacing.
mergeOrdAtoms :: TextKit -> [StyledChar] -> [MathBox]
mergeOrdAtoms _ [] = []
mergeOrdAtoms kit (sc : rest)
  | scAtom sc == AOrd =
      let (same, more) = span (\x -> scAtom x == AOrd && scRp x == scRp sc) rest
          grp = sc : same
          t = T.pack (map scChar grp)
          isSingle = length grp == 1
          itEnd = scItalic (last grp)
      in measureTextBox kit (scRp sc) t AOrd isSingle itEnd : mergeOrdAtoms kit more
  | otherwise =
      measureTextBox kit (scRp sc) (T.singleton (scChar sc)) (scAtom sc) True (scItalic sc)
      : mergeOrdAtoms kit rest

-- | Measure a text piece using 'tkMeasure' for advance width and 'tkGlyphBox'
-- (when available) for tight vertical ink ascent/descent.
measureTextBox :: TextKit -> RunProps -> T.Text -> AtomCls -> Bool -> Bool -> MathBox
measureTextBox kit rp txt cls isSingle itEnd =
  let ext = tkMeasure kit rp txt
      (asc, desc) = tightVertBounds kit rp txt ext
      draw ox oy acc = tkDraw kit rp (Pt ox oy) txt ++ acc
  in mkBox (max 0 (teW ext)) asc desc draw cls isSingle itEnd

tightVertBounds :: TextKit -> RunProps -> T.Text -> TextExtent -> (Twip64, Twip64)
tightVertBounds kit rp txt ext
  | T.null txt = (0, 0)
  | otherwise =
      let boxes = [ r | c <- T.unpack txt, not (isSpace c)
                      , Just r@(Rect _ y0 _ y1) <- [tkGlyphBox kit rp c]
                      , isFinite y0, isFinite y1, y1 >= y0 ]
      in case boxes of
           [] -> (max 0 (teAsc ext), max 0 (teDesc ext))
           bs ->
             let topY = minimum [ y0 | Rect _ y0 _ _ <- bs ]
                 botY = maximum [ y1 | Rect _ _ _ y1 <- bs ]
             in (max 0 (ptToTwip64 (negate topY)), max 0 (ptToTwip64 botY))

------------------------------------------------------------------------------
-- Fractions (m:f)

layoutFrac :: LayEnv -> TeXStyle -> Int -> FracType -> [MathNode] -> [MathNode] -> LM MathBox
layoutFrac env st d ft numNodes denNodes = case ft of
  FracLinear -> do
    numB <- layoutRow env st d numNodes
    denB <- layoutRow env st d denNodes
    g <- spendGlyphs 1
    let mm = mathMetrics (leKit env) (leBase env) st
        rp = (leBase env) { rpSizeHp = styleSizeHp (rpSizeHp (leBase env)) st }
        slashB = if g > 0 then measureTextBox (leKit env) rp "/" AOrd True False else emptyBox
    return (packRow mm st [numB, slashB, denB])

  FracSkewed -> do
    let nSt = fracNumStyle st
        dSt = fracDenStyle st
        mm = mathMetrics (leKit env) (leBase env) st
    numB <- layoutRow env nSt d numNodes
    denB <- layoutRow env dSt d denNodes
    let em = mmEm mm
        numShift = (em * 25) `div` 100
        denShift = (em * 20) `div` 100
        slashW = (em * 35) `div` 100
        totalW = clampTwip64 (mbW numB + slashW + mbW denB)
        asc = max (mbAsc numB + numShift) (max 0 (mbAsc denB - denShift))
        desc = max (mbDesc denB + denShift) (max 0 (mbDesc numB - numShift))
        col = leColor env
        thickPt = twip64ToPt (mmRuleThick mm)
        xSlash0 = twip64ToPt (mbW numB)
        xSlash1 = xSlash0 + twip64ToPt slashW
        yTopPt = negate (twip64ToPt asc)
        yBotPt = twip64ToPt desc
        slashStroke = defaultStroke { ssWidth = thickPt, ssCap = CapRound }
        draw ox oy acc =
          let p = [ MoveTo (Pt (ox + xSlash0 + 0.1 * twip64ToPt slashW) (oy + yBotPt * 0.9))
                  , LineTo (Pt (ox + xSlash1 - 0.1 * twip64ToPt slashW) (oy + yTopPt * 0.9)) ]
              cSlash = CStroke identityA slashStroke (PSolid col) p
              d1 = mbDraw numB ox (oy - twip64ToPt numShift)
              d2 = mbDraw denB (ox + xSlash1) (oy + twip64ToPt denShift)
          in d1 (cSlash : d2 acc)
    return (mkBox totalW asc desc draw AInner False False)

  _ -> do
    -- FracBar or FracNoBar (TeXbook Appendix G Rule 15)
    let nSt = fracNumStyle st
        dSt = fracDenStyle st
        mm = mathMetrics (leKit env) (leBase env) st
    numB <- layoutRow env nSt d numNodes
    denB <- layoutRow env dSt d denNodes
    let theta = mmRuleThick mm
        halfThetaUp = (theta + 1) `div` 2
        axis = mmAxis mm
        barTop = axis + halfThetaUp
        barBot = axis - halfThetaUp
        hasBar = ft == FracBar
        -- TeXbook Rule 15d (with bar) / 15c (no bar)
        (u, v)
          | hasBar =
              let u0 = max (mmNumShiftUp mm) (barTop + mmNumGapMin mm + mbDesc numB)
                  v0 = max (mmDenShiftDown mm) (mbAsc denB + mmDenGapMin mm - barBot)
              in (u0, v0)
          | otherwise =
              let minClr = if isDisplayStyle st then theta * 7 else theta * 3
                  u0 = mmNumShiftUp mm
                  v0 = mmDenShiftDown mm
                  clr = (u0 - mbDesc numB) - (mbAsc denB - v0)
                  delta = if clr < minClr then (minClr - clr + 1) `div` 2 else 0
              in (u0 + delta, v0 + delta)
        overhang = if hasBar then mmEm mm `div` 12 else 0
        sidePad = mmEm mm `div` 10
        innerW = max (mbW numB) (mbW denB)
        barW = innerW + 2 * overhang
        totalW = clampTwip64 (barW + 2 * sidePad)
        numX = sidePad + (barW - mbW numB) `div` 2
        denX = sidePad + (barW - mbW denB) `div` 2
        asc = max (mbAsc numB + u) (max barTop (max 0 (mbAsc denB - v)))
        desc = max (mbDesc denB + v) (max (negate barBot) (max 0 (mbDesc numB - u)))
        col = leColor env
        draw ox oy acc =
          let barCmds
                | not hasBar || barW <= 0 = []
                | otherwise =
                    let bx = ox + twip64ToPt sidePad
                        by = oy - twip64ToPt axis - twip64ToPt theta / 2
                        bw = twip64ToPt barW
                        bh = twip64ToPt theta
                    in [CFill identityA NonZero (PSolid col) (rectPath bx by bw bh)]
              dNum = mbDraw numB (ox + twip64ToPt numX) (oy - twip64ToPt u)
              dDen = mbDraw denB (ox + twip64ToPt denX) (oy + twip64ToPt v)
          in dNum (barCmds ++ dDen acc)
    return (mkBox totalW asc desc draw AInner False False)

------------------------------------------------------------------------------
-- Radicals (m:rad)

layoutRad :: LayEnv -> TeXStyle -> Int -> Bool -> [MathNode] -> [MathNode] -> LM MathBox
layoutRad env st d degHide degNodes baseNodes = do
  let mm = mathMetrics (leKit env) (leBase env) st
      em = mmEm mm
  radB <- layoutRow env (cramp st) d baseNodes
  degB <- if degHide || null degNodes
            then return Nothing
            else Just <$> layoutRow env StScriptScript d degNodes
  let theta = mmRuleThick mm
      phi0 = if isDisplayStyle st then mmXHeight mm `div` 3 else mmXHeight mm `div` 4
      phi = max (theta * 3) phi0
      -- Ensure non-empty vertical span even for empty radicand.
      radAsc = max (mmXHeight mm) (mbAsc radB)
      radDesc = mbDesc radB
      barBotY = negate (radAsc + phi)
      barTopY = barBotY - theta
      radBotY = max (radDesc + theta) (theta * 2)
      totalH = max (theta * 4) (radBotY - barTopY)
      hookW = max ((em * 55) `div` 100) (min ((em * 95) `div` 100) ((em * 48) `div` 100 + totalH `div` 9))
      padL = em `div` 16
      padR = em `div` 10
      -- Optional degree nestled in the radical's top-left crook.
      (extraLeft, degPlacement) = case degB of
        Nothing -> (0, Nothing)
        Just db ->
          let crookX = (hookW * 42) `div` 100
              degRight = crookX - (em `div` 14)
              shiftR = max 0 (mbW db - degRight)
              degX = shiftR + degRight - mbW db
              -- Place bottom of degree 55% up from the radical bottom.
              degBotY = radBotY - (totalH * 55) `div` 100
              degBaseY = degBotY - mbDesc db
          in (shiftR, Just (degX, degBaseY, db))
      radStartX = extraLeft
      contentX = radStartX + hookW + padL
      vincEndX = contentX + mbW radB + padR
      totalW = clampTwip64 (vincEndX + em `div` 16)
      degAsc = case degPlacement of
        Just (_, dby, db) -> max 0 (mbAsc db - dby)
        Nothing           -> 0
      asc = max (max 0 (negate barTopY)) degAsc
      desc = max 0 radBotY
      col = leColor env
      draw ox oy acc =
        let x0 = ox + twip64ToPt radStartX
            hw = twip64ToPt hookW
            xEnd = ox + twip64ToPt (radStartX + hookW)
            xRight = ox + twip64ToPt vincEndX
            yTop = oy + twip64ToPt barTopY
            yBot = oy + twip64ToPt radBotY
            th = twip64ToPt theta
            hPt = max 1 (yBot - yTop)
            yMid = yTop + 0.54 * hPt
            xTick = x0 + 0.18 * hw
            xVtx = x0 + 0.46 * hw
            -- Filled radical sign (serif + thick downstroke + thin upstroke + vinculum)
            thickW = max th (1.9 * th)
            surdPath =
              [ MoveTo (Pt x0 (yMid + 0.04 * hPt))
              , LineTo (Pt xTick (yMid - 0.06 * hPt))
              , LineTo (Pt (xVtx + 0.15 * th) (yBot - 1.4 * th))
              , LineTo (Pt (xEnd - 0.35 * th) yTop)
              , LineTo (Pt xRight yTop)
              , LineTo (Pt xRight (yTop + th))
              , LineTo (Pt (xEnd + 0.35 * th) (yTop + th))
              , LineTo (Pt (xVtx + 0.25 * th) yBot)
              , LineTo (Pt (xVtx - 0.55 * thickW) yBot)
              , LineTo (Pt (xTick - 0.55 * thickW) (yMid - 0.02 * hPt))
              , LineTo (Pt (x0 + 0.25 * th) (yMid + 0.08 * hPt))
              , ClosePath
              ]
            cSurd = CFill identityA NonZero (PSolid col) surdPath
            dRad = mbDraw radB (ox + twip64ToPt contentX) oy
            dDeg = case degPlacement of
              Nothing -> id
              Just (dx, dby, db) -> mbDraw db (ox + twip64ToPt dx) (oy + twip64ToPt dby)
        in dDeg (cSurd : dRad acc)
  return (mkBox totalW asc desc draw AOrd False False)

------------------------------------------------------------------------------
-- Scripts (m:sSup, m:sSub, m:sSubSup, m:sPre)

-- | Compute TeXbook Appendix G Rule 18 vertical shifts @(supShiftUp, subShiftDown)@
-- for scripts attached to a base box.
computeScriptShifts :: MathMetrics -> MathBox -> Maybe MathBox -> Maybe MathBox -> (Twip64, Twip64)
computeScriptShifts mm baseB mSub mSup =
  let u0 = if mbSingleChar baseB then 0 else max 0 (mbAsc baseB - mmSupDrop mm)
      v0 = if mbSingleChar baseB then 0 else mbDesc baseB + mmSubDrop mm
      theta = mmRuleThick mm
      xh = mmXHeight mm
  in case (mSub, mSup) of
       (Nothing, Just supB) ->
         let u = max (max u0 (mmSupShiftUp mm)) (mbDesc supB + mmSupBotMin mm)
         in (u, 0)
       (Just subB, Nothing) ->
         let v = max (max v0 (mmSubShiftAlone mm)) (mbAsc subB - mmSubTopMax mm)
         in (0, v)
       (Just subB, Just supB) ->
         let u1 = max (max u0 (mmSupShiftUp mm)) (mbDesc supB + mmSupBotMin mm)
             v1 = max (max v0 (mmSubShiftWithSup mm)) (mbAsc subB - mmSubTopMax mm)
             gap = (u1 - mbDesc supB) - (mbAsc subB - v1)
             minGap = theta * 4
         in if gap >= minGap
              then (u1, v1)
              else
                let deficit = minGap - gap
                    maxSupBot = (xh * 4) `div` 5
                    raiseU = max 0 (min deficit (maxSupBot - (u1 - mbDesc supB)))
                    lowerV = deficit - raiseU
                in (u1 + raiseU, v1 + lowerV)
       (Nothing, Nothing) -> (0, 0)

layoutScripts :: LayEnv -> TeXStyle -> Int -> [MathNode] -> Maybe [MathNode] -> Maybe [MathNode] -> LM MathBox
layoutScripts env st d baseNodes mSubNodes mSupNodes = do
  let mm = mathMetrics (leKit env) (leBase env) st
  baseB <- layoutRow env st d baseNodes
  mSubB <- traverse (layoutRow env (subStyle st) d) mSubNodes
  mSupB <- traverse (layoutRow env (supStyle st) d) mSupNodes
  let (u, v) = computeScriptShifts mm baseB mSubB mSupB
      itCorr = if mbItalicEnd baseB then mmEm mm `div` 16 else 0
      scriptPad = mmEm mm `div` 24
      supX = mbW baseB + itCorr
      subX = mbW baseB
      supW = maybe 0 (\b -> itCorr + mbW b + scriptPad) mSupB
      subW = maybe 0 (\b -> mbW b + scriptPad) mSubB
      totalW = clampTwip64 (mbW baseB + max supW subW)
      asc = maximum [ mbAsc baseB
                    , maybe 0 (\b -> mbAsc b + u) mSupB
                    , maybe 0 (\b -> max 0 (mbAsc b - v)) mSubB ]
      desc = maximum [ mbDesc baseB
                     , maybe 0 (\b -> mbDesc b + v) mSubB
                     , maybe 0 (\b -> max 0 (mbDesc b - u)) mSupB ]
      draw ox oy acc =
        let dBase = mbDraw baseB ox oy
            dSup = maybe id (\b -> mbDraw b (ox + twip64ToPt supX) (oy - twip64ToPt u)) mSupB
            dSub = maybe id (\b -> mbDraw b (ox + twip64ToPt subX) (oy + twip64ToPt v)) mSubB
        in dBase (dSup (dSub acc))
  return (MathBox totalW asc desc draw (mbFirstAtom baseB) (mbLastAtom baseB) False False)

layoutPreScripts :: LayEnv -> TeXStyle -> Int -> [MathNode] -> [MathNode] -> [MathNode] -> LM MathBox
layoutPreScripts env st d preSubNodes preSupNodes baseNodes = do
  let mm = mathMetrics (leKit env) (leBase env) st
  baseB <- layoutRow env st d baseNodes
  mSubB <- if null preSubNodes then return Nothing else Just <$> layoutRow env (subStyle st) d preSubNodes
  mSupB <- if null preSupNodes then return Nothing else Just <$> layoutRow env (supStyle st) d preSupNodes
  let (u, v) = computeScriptShifts mm baseB mSubB mSupB
      gap = mmEm mm `div` 18
      preW = max (maybe 0 mbW mSubB) (maybe 0 mbW mSupB)
      baseX = if preW > 0 then preW + gap else 0
      totalW = clampTwip64 (baseX + mbW baseB)
      asc = maximum [ mbAsc baseB
                    , maybe 0 (\b -> mbAsc b + u) mSupB
                    , maybe 0 (\b -> max 0 (mbAsc b - v)) mSubB ]
      desc = maximum [ mbDesc baseB
                     , maybe 0 (\b -> mbDesc b + v) mSubB
                     , maybe 0 (\b -> max 0 (mbDesc b - u)) mSupB ]
      draw ox oy acc =
        let dSup = maybe id (\b -> mbDraw b (ox + twip64ToPt (preW - mbW b)) (oy - twip64ToPt u)) mSupB
            dSub = maybe id (\b -> mbDraw b (ox + twip64ToPt (preW - mbW b)) (oy + twip64ToPt v)) mSubB
            dBase = mbDraw baseB (ox + twip64ToPt baseX) oy
        in dSup (dSub (dBase acc))
  return (MathBox totalW asc desc draw (mbFirstAtom baseB) (mbLastAtom baseB) False (mbItalicEnd baseB))

------------------------------------------------------------------------------
-- N-ary Operators (m:nary)

layoutNary :: LayEnv -> TeXStyle -> Int -> Char -> LimLoc -> Bool -> Bool -> Bool
           -> [MathNode] -> [MathNode] -> [MathNode] -> LM MathBox
layoutNary env st d ch limLoc subHide supHide grow subNodes supNodes baseNodes = do
  let kit = leKit env
      mm = mathMetrics kit (leBase env) st
      em = mmEm mm
      disp = isDisplayStyle st
  baseB <- layoutRow env st d baseNodes
  mSubB <- if subHide || null subNodes
             then return Nothing
             else Just <$> layoutRow env (subStyle st) d subNodes
  mSupB <- if supHide || null supNodes
             then return Nothing
             else Just <$> layoutRow env (supStyle st) d supNodes
  let baseScale
        | disp && isIntegralChar ch = 1.85
        | disp                      = 1.55
        | isIntegralChar ch         = 1.25
        | isScriptStyle st          = 1.0
        | otherwise                 = 1.15
      contentH = mbAsc baseB + mbDesc baseB
      growScale
        | grow && contentH > em =
            min 3.0 (max baseScale (twip64ToPt contentH / max 1 (twip64ToPt em)))
        | otherwise = baseScale
      curHp = styleSizeHp (rpSizeHp (leBase env)) st
      opHp = max 2 (min 3276 (round (fromIntegral curHp * growScale)))
      opRp = (leBase env) { rpSizeHp = opHp, rpBold = False, rpItalic = False }
      opTxt = T.singleton ch
  g <- spendGlyphs 1
  let opRaw = if g > 0 then measureTextBox kit opRp opTxt AOp True False else emptyBox
      -- Centre the operator vertically on the math axis.
      opMidAbove = (mbAsc opRaw - mbDesc opRaw) `div` 2
      opShiftDown = opMidAbove - mmAxis mm  -- positive = shift down
      opAsc = max 0 (mbAsc opRaw - opShiftDown)
      opDesc = max 0 (mbDesc opRaw + opShiftDown)
      opDraw ox oy acc = mbDraw opRaw ox (oy + twip64ToPt opShiftDown) acc
      opBox = mkBox (mbW opRaw) opAsc opDesc opDraw AOp True False
      opWithLimits = case limLoc of
        LimUndOvr -> placeLimitsUndOvr mm opBox mSubB mSupB
        LimSubSup -> placeLimitsSubSup mm (isIntegralChar ch) opBox mSubB mSupB
  if null baseNodes
    then return opWithLimits
    else return (packRow mm st [opWithLimits, baseB])

placeLimitsUndOvr :: MathMetrics -> MathBox -> Maybe MathBox -> Maybe MathBox -> MathBox
placeLimitsUndOvr mm opB mSub mSup =
  let gap = max ((mmEm mm * 12) `div` 100) ((mmRuleThick mm * 5) `div` 2)
      w = maximum [mbW opB, maybe 0 mbW mSub, maybe 0 mbW mSup]
      opX = (w - mbW opB) `div` 2
      (supBaseY, totalAsc) = case mSup of
        Nothing -> (0, mbAsc opB)
        Just sb ->
          let sy = negate (mbAsc opB + gap + mbDesc sb)
          in (sy, max (mbAsc opB) (mbAsc sb - sy))
      (subBaseY, totalDesc) = case mSub of
        Nothing -> (0, mbDesc opB)
        Just sb ->
          let sy = mbDesc opB + gap + mbAsc sb
          in (sy, max (mbDesc opB) (mbDesc sb + sy))
      draw ox oy acc =
        let dOp  = mbDraw opB (ox + twip64ToPt opX) oy
            dSup = maybe id (\sb -> mbDraw sb (ox + twip64ToPt ((w - mbW sb) `div` 2)) (oy + twip64ToPt supBaseY)) mSup
            dSub = maybe id (\sb -> mbDraw sb (ox + twip64ToPt ((w - mbW sb) `div` 2)) (oy + twip64ToPt subBaseY)) mSub
        in dOp (dSup (dSub acc))
  in mkBox w totalAsc totalDesc draw AOp False False

placeLimitsSubSup :: MathMetrics -> Bool -> MathBox -> Maybe MathBox -> Maybe MathBox -> MathBox
placeLimitsSubSup mm isInt opB mSub mSup =
  let em = mmEm mm
      supDx = if isInt then em `div` 10 else em `div` 20
      subDx = em `div` 24
      -- Attach scripts relative to the tall operator's top and bottom.
      u0 = max (mmSupShiftUp mm) (mbAsc opB - (em * 28) `div` 100)
      v0 = max (mmSubShiftWithSup mm) (mbDesc opB - (em * 12) `div` 100)
      u1 = maybe 0 (\sb -> max u0 (mbDesc sb + mmSupBotMin mm)) mSup
      v1 = maybe 0 (\sb -> max v0 (mbAsc sb - mmSubTopMax mm)) mSub
      (u, v) = case (mSub, mSup) of
        (Just subB, Just supB) ->
          let gap = (u1 - mbDesc supB) - (mbAsc subB - v1)
              minGap = mmRuleThick mm * 4
          in if gap < minGap
               then let d = (minGap - gap + 1) `div` 2 in (u1 + d, v1 + d)
               else (u1, v1)
        _ -> (u1, v1)
      supEnd = maybe 0 (\sb -> supDx + mbW sb) mSup
      subEnd = maybe 0 (\sb -> subDx + mbW sb) mSub
      totalW = clampTwip64 (mbW opB + max supEnd subEnd)
      asc = maximum [mbAsc opB, maybe 0 (\sb -> mbAsc sb + u) mSup]
      desc = maximum [mbDesc opB, maybe 0 (\sb -> mbDesc sb + v) mSub]
      draw ox oy acc =
        let dOp  = mbDraw opB ox oy
            dSup = maybe id (\sb -> mbDraw sb (ox + twip64ToPt (mbW opB + supDx)) (oy - twip64ToPt u)) mSup
            dSub = maybe id (\sb -> mbDraw sb (ox + twip64ToPt (mbW opB + subDx)) (oy + twip64ToPt v)) mSub
        in dOp (dSup (dSub acc))
  in mkBox totalW asc desc draw AOp False False

------------------------------------------------------------------------------
-- Stretchy Delimiters (m:d)

layoutDelim :: LayEnv -> TeXStyle -> Int -> Maybe Char -> Maybe Char -> Maybe Char
            -> Bool -> Bool -> [[MathNode]] -> LM MathBox
layoutDelim env st d begChr sepChr endChr grow isMatch elemRows = do
  let mm = mathMetrics (leKit env) (leBase env) st
      em = mmEm mm
      axis = mmAxis mm
      (cappedRows, extraRows) = splitAt maxDelimElems elemRows
  if null extraRows then return () else layNote "delimiter elements capped"
  elemBoxes <- mapMWhileLayFuel (layoutRow env st d) cappedRows
  let maxAsc = maximum (0 : map mbAsc elemBoxes)
      maxDesc = maximum (0 : map mbDesc elemBoxes)
      margin = (em * 6) `div` 100
      (delTop, delBot)
        | not grow =
            let halfD = (em * 55) `div` 100
            in (axis + halfD, max 0 (halfD - axis))
        | isMatch =
            ( max (axis + (em * 50) `div` 100) (maxAsc + margin)
            , max (max 0 ((em * 50) `div` 100 - axis)) (maxDesc + margin) )
        | otherwise =
            -- Symmetric about the math axis.
            let dUp = max 0 (maxAsc - axis)
                dDn = max 0 (maxDesc + axis)
                halfH = max ((em * 55) `div` 100) (max dUp dDn + margin)
            in (axis + halfH, max 0 (halfH - axis))
      mkDel mc = case mc of
        Nothing -> return []
        Just ch -> (:[]) <$> buildDelimiter env st mm ch delTop delBot grow
      mkSep = case sepChr of
        Nothing -> return []
        Just sc
          | sc == ',' || sc == ';' -> do
              g <- spendGlyphs 1
              if g <= 0
                then return []
                else do
                  let rp = (leBase env) { rpSizeHp = styleSizeHp (rpSizeHp (leBase env)) st }
                  return [measureTextBox (leKit env) rp (T.singleton sc) APunct True False]
          | otherwise ->
              (:[]) <$> buildDelimiter env st mm sc delTop delBot grow
      interleave [] = return []
      interleave [x] = return [x]
      interleave (x : xs) = do
        s <- mkSep
        rest <- interleave xs
        return (x : s ++ rest)
  openParts <- mkDel begChr
  midParts <- interleave elemBoxes
  closeParts <- mkDel endChr
  let parts = openParts ++ midParts ++ closeParts
      packed = packRow mm st parts
  return packed { mbFirstAtom = AInner, mbLastAtom = AInner }

buildDelimiter :: LayEnv -> TeXStyle -> MathMetrics -> Char -> Twip64 -> Twip64 -> Bool -> LM MathBox
buildDelimiter env st mm ch delTop delBot grow =
  let kit = leKit env
      em = mmEm mm
      emPt = twip64ToPt em
      delH = delTop + delBot
      rp = (leBase env) { rpSizeHp = styleSizeHp (rpSizeHp (leBase env)) st, rpBold = False, rpItalic = False }
      useGlyph = (not grow || delH <= (em * 118) `div` 100) && isJust (tkGlyphBox kit rp ch)
      cls = case classifyChar ch of
              AOpen  -> AOpen
              AClose -> AClose
              _      -> AOrd
  in if useGlyph
       then do
         g <- spendGlyphs 1
         if g <= 0
           then return emptyBox
           else return (measureTextBox kit rp (T.singleton ch) cls True False)
       else case proceduralDelim (leColor env) emPt ch (twip64ToPt delTop) (twip64ToPt delBot) of
              Just (wPt, drawFn) ->
                return (mkBox (ptToTwip64 wPt) delTop delBot drawFn cls True False)
              Nothing -> do
                g <- spendGlyphs 1
                if g <= 0
                  then return emptyBox
                  else return (scaledGlyphDelim kit rp ch delTop delBot cls)

-- | Procedural vector paths for the 14 standard stretchy delimiters:
-- @( ) [ ] { } | ‖ ⌈ ⌉ ⌊ ⌋ ⟨ ⟩@.
proceduralDelim :: Color -> Double -> Char -> Double -> Double -> Maybe (Double, Double -> Double -> [Cmd] -> [Cmd])
proceduralDelim col emPt ch topPt botPt =
  let yTop = negate topPt
      yBot = botPt
      h = max 1.0 (yBot - yTop)
      yMid = (yTop + yBot) / 2
      sw = max 0.45 (min (0.085 * emPt) (0.052 * emPt + 0.008 * h))
      stRound = defaultStroke { ssWidth = sw, ssCap = CapRound, ssJoin = JoinRound }
      stMiter = defaultStroke { ssWidth = sw, ssCap = CapButt, ssJoin = JoinMiter }
      paint = PSolid col
      fillP p = \ox oy acc -> CFill (translateA ox oy) NonZero paint p : acc
      strokeP s p = \ox oy acc -> CStroke (translateA ox oy) s paint p : acc
  in case ch of
    '(' ->
      let w = max (0.30 * emPt) (min (0.58 * emPt) (0.22 * emPt + 0.055 * h))
          xR = w * 0.86
          xL = w * 0.14
          tMid = min (w * 0.38) (sw * 1.45)
          tTip = sw * 0.35
          p = [ MoveTo (Pt xR yTop)
              , CubicTo (Pt xL (yTop + h * 0.20)) (Pt xL (yBot - h * 0.20)) (Pt xR yBot)
              , LineTo (Pt (xR + tTip) (yBot - 0.15 * sw))
              , CubicTo (Pt (xL + tMid) (yBot - h * 0.20)) (Pt (xL + tMid) (yTop + h * 0.20)) (Pt (xR + tTip) (yTop + 0.15 * sw))
              , ClosePath ]
      in Just (w, fillP p)

    ')' ->
      let w = max (0.30 * emPt) (min (0.58 * emPt) (0.22 * emPt + 0.055 * h))
          xL = w * 0.14
          xR = w * 0.86
          tMid = min (w * 0.38) (sw * 1.45)
          tTip = sw * 0.35
          p = [ MoveTo (Pt xL yTop)
              , CubicTo (Pt xR (yTop + h * 0.20)) (Pt xR (yBot - h * 0.20)) (Pt xL yBot)
              , LineTo (Pt (xL - tTip) (yBot - 0.15 * sw))
              , CubicTo (Pt (xR - tMid) (yBot - h * 0.20)) (Pt (xR - tMid) (yTop + h * 0.20)) (Pt (xL - tTip) (yTop + 0.15 * sw))
              , ClosePath ]
      in Just (w, fillP p)

    '[' ->
      let w = max (0.28 * emPt) (min (0.46 * emPt) (0.26 * emPt + 0.02 * h))
          xStem = w * 0.22
          xEnd = w * 0.88
          stemW = sw * 1.15
          draw ox oy acc =
            CFill (translateA ox oy) NonZero paint (rectPath xStem yTop stemW h)
            : CFill (translateA ox oy) NonZero paint (rectPath xStem yTop (xEnd - xStem) sw)
            : CFill (translateA ox oy) NonZero paint (rectPath xStem (yBot - sw) (xEnd - xStem) sw)
            : acc
      in Just (w, draw)

    ']' ->
      let w = max (0.28 * emPt) (min (0.46 * emPt) (0.26 * emPt + 0.02 * h))
          xStart = w * 0.12
          stemW = sw * 1.15
          xStem = w * 0.78 - stemW
          draw ox oy acc =
            CFill (translateA ox oy) NonZero paint (rectPath xStem yTop stemW h)
            : CFill (translateA ox oy) NonZero paint (rectPath xStart yTop (xStem + stemW - xStart) sw)
            : CFill (translateA ox oy) NonZero paint (rectPath xStart (yBot - sw) (xStem + stemW - xStart) sw)
            : acc
      in Just (w, draw)

    '{' ->
      let w = max (0.38 * emPt) (min (0.64 * emPt) (0.34 * emPt + 0.04 * h))
          xR = w * 0.88
          xM = w * 0.48
          xL = w * 0.12
          ins = sw * 0.5
          yt = yTop + ins
          yb = yBot - ins
          q = min (0.22 * h) (0.45 * emPt)
          p = [ MoveTo (Pt xR yt)
              , CubicTo (Pt xM yt) (Pt xM (yt + 0.35 * q)) (Pt xM (yt + q))
              , LineTo (Pt xM (yMid - q))
              , CubicTo (Pt xM (yMid - 0.35 * q)) (Pt xM yMid) (Pt xL yMid)
              , CubicTo (Pt xM yMid) (Pt xM (yMid + 0.35 * q)) (Pt xM (yMid + q))
              , LineTo (Pt xM (yb - q))
              , CubicTo (Pt xM (yb - 0.35 * q)) (Pt xM yb) (Pt xR yb) ]
      in Just (w, strokeP stRound p)

    '}' ->
      let w = max (0.38 * emPt) (min (0.64 * emPt) (0.34 * emPt + 0.04 * h))
          xL = w * 0.12
          xM = w * 0.52
          xR = w * 0.88
          ins = sw * 0.5
          yt = yTop + ins
          yb = yBot - ins
          q = min (0.22 * h) (0.45 * emPt)
          p = [ MoveTo (Pt xL yt)
              , CubicTo (Pt xM yt) (Pt xM (yt + 0.35 * q)) (Pt xM (yt + q))
              , LineTo (Pt xM (yMid - q))
              , CubicTo (Pt xM (yMid - 0.35 * q)) (Pt xM yMid) (Pt xR yMid)
              , CubicTo (Pt xM yMid) (Pt xM (yMid + 0.35 * q)) (Pt xM (yMid + q))
              , LineTo (Pt xM (yb - q))
              , CubicTo (Pt xM (yb - 0.35 * q)) (Pt xM yb) (Pt xL yb) ]
      in Just (w, strokeP stRound p)

    '|' ->
      let w = max (0.26 * emPt) (sw * 3.0)
          x = (w - sw) / 2
      in Just (w, fillP (rectPath x yTop sw h))

    '\x2016' -> -- ‖
      let gap = max (0.10 * emPt) (sw * 1.6)
          w = max (0.42 * emPt) (2 * sw + gap + 0.14 * emPt)
          x1 = (w - (2 * sw + gap)) / 2
          x2 = x1 + sw + gap
          draw ox oy acc =
            CFill (translateA ox oy) NonZero paint (rectPath x1 yTop sw h)
            : CFill (translateA ox oy) NonZero paint (rectPath x2 yTop sw h)
            : acc
      in Just (w, draw)

    '\x2308' -> -- ⌈
      let w = max (0.28 * emPt) (min (0.46 * emPt) (0.26 * emPt + 0.02 * h))
          xStem = w * 0.22
          xEnd = w * 0.88
          stemW = sw * 1.15
          draw ox oy acc =
            CFill (translateA ox oy) NonZero paint (rectPath xStem yTop stemW h)
            : CFill (translateA ox oy) NonZero paint (rectPath xStem yTop (xEnd - xStem) sw)
            : acc
      in Just (w, draw)

    '\x2309' -> -- ⌉
      let w = max (0.28 * emPt) (min (0.46 * emPt) (0.26 * emPt + 0.02 * h))
          xStart = w * 0.12
          stemW = sw * 1.15
          xStem = w * 0.78 - stemW
          draw ox oy acc =
            CFill (translateA ox oy) NonZero paint (rectPath xStem yTop stemW h)
            : CFill (translateA ox oy) NonZero paint (rectPath xStart yTop (xStem + stemW - xStart) sw)
            : acc
      in Just (w, draw)

    '\x230a' -> -- ⌊
      let w = max (0.28 * emPt) (min (0.46 * emPt) (0.26 * emPt + 0.02 * h))
          xStem = w * 0.22
          xEnd = w * 0.88
          stemW = sw * 1.15
          draw ox oy acc =
            CFill (translateA ox oy) NonZero paint (rectPath xStem yTop stemW h)
            : CFill (translateA ox oy) NonZero paint (rectPath xStem (yBot - sw) (xEnd - xStem) sw)
            : acc
      in Just (w, draw)

    '\x230b' -> -- ⌋
      let w = max (0.28 * emPt) (min (0.46 * emPt) (0.26 * emPt + 0.02 * h))
          xStart = w * 0.12
          stemW = sw * 1.15
          xStem = w * 0.78 - stemW
          draw ox oy acc =
            CFill (translateA ox oy) NonZero paint (rectPath xStem yTop stemW h)
            : CFill (translateA ox oy) NonZero paint (rectPath xStart (yBot - sw) (xStem + stemW - xStart) sw)
            : acc
      in Just (w, draw)

    c | c == '\x27e8' || c == '\x2329' -> -- ⟨
      let w = max (0.34 * emPt) (min (0.62 * emPt) (0.28 * emPt + 0.05 * h))
          ins = sw * 0.5
          p = [ MoveTo (Pt (w * 0.86) (yTop + ins))
              , LineTo (Pt (w * 0.18) yMid)
              , LineTo (Pt (w * 0.86) (yBot - ins)) ]
      in Just (w, strokeP stMiter p)

    c | c == '\x27e9' || c == '\x232a' -> -- ⟩
      let w = max (0.34 * emPt) (min (0.62 * emPt) (0.28 * emPt + 0.05 * h))
          ins = sw * 0.5
          p = [ MoveTo (Pt (w * 0.14) (yTop + ins))
              , LineTo (Pt (w * 0.82) yMid)
              , LineTo (Pt (w * 0.14) (yBot - ins)) ]
      in Just (w, strokeP stMiter p)

    _ -> Nothing

-- | Fallback for any non-standard delimiter character: scale the glyph
-- vertically (bounded to [1, 8]) to cover @[ -delTop, +delBot ]@.
scaledGlyphDelim :: TextKit -> RunProps -> Char -> Twip64 -> Twip64 -> AtomCls -> MathBox
scaledGlyphDelim kit rp ch delTop delBot cls =
  let raw = measureTextBox kit rp (T.singleton ch) cls True False
      rawH = max 1 (mbAsc raw + mbDesc raw)
      targetH = max 1 (delTop + delBot)
      sy = max 1.0 (min 8.0 (twip64ToPt targetH / twip64ToPt rawH))
      sx = min 2.0 (1.0 + (sy - 1.0) * 0.25)
      rawMid = twip64ToPt (mbDesc raw - mbAsc raw) / 2
      targetMid = twip64ToPt (delBot - delTop) / 2
      w = ptToTwip64 (twip64ToPt (mbW raw) * sx)
      draw ox oy acc =
        let cmds = tkDraw kit rp (Pt 0 0) (T.singleton ch)
            -- Map rawMid -> targetMid around (ox, oy)
            ty = oy + targetMid - sy * rawMid
            m = Affine sx 0 0 sy ox ty
        in if null cmds then acc else CTransform m cmds : acc
  in mkBox w delTop delBot draw cls True False

------------------------------------------------------------------------------
-- Matrices (m:m)

layoutMatrix :: LayEnv -> TeXStyle -> Int -> [Align] -> Bool -> Twip64 -> Twip64
             -> [[[MathNode]]] -> LM MathBox
layoutMatrix env st d aligns _plcHide rGapOverride cGapOverride rows = do
  let mm = mathMetrics (leKit env) (leBase env) st
      em = mmEm mm
      cellSt = matrixCellStyle st
      cappedRows = take maxMatrixRows rows
  grid <- mapMWhileLayFuel (\row -> mapMWhileLayFuel (layoutRow env cellSt d) (take maxMatrixCols row)) cappedRows
  let nCols = maximum (0 : map length grid)
      colW j = maximum (0 : [ mbW (r !! j) | r <- grid, j < length r ])
      colWs = [ colW j | j <- [0 .. nCols - 1] ]
      colAl j = if j < length aligns then aligns !! j else AlCenter
      colGap = if cGapOverride > 0 then cGapOverride else (em * 80) `div` 100
      rowGap = if rGapOverride > 0 then rGapOverride else (em * 25) `div` 100
      colXs = scanl (\x w -> clampTwip64 (x + w + colGap)) 0 colWs
      totalW = case colWs of
        [] -> 0
        _  -> clampTwip64 (sum colWs + fromIntegral (max 0 (nCols - 1)) * colGap)
      minAsc = (em * 70) `div` 100
      minDesc = (em * 25) `div` 100
      rowMetrics r = (max minAsc (maximum (0 : map mbAsc r)), max minDesc (maximum (0 : map mbDesc r)))
      rMets = map rowMetrics grid
      totalH = sum [ a + b | (a, b) <- rMets ] + fromIntegral (max 0 (length grid - 1)) * rowGap
      -- Centre vertically on the math axis.
      yTop = negate (mmAxis mm + totalH `div` 2)
      rowBases = placeRows yTop rMets
      placeRows _ [] = []
      placeRows y ((a, b) : rest) =
        let by = y + a
        in by : placeRows (by + b + rowGap) rest
      draw ox oy acc =
        foldr drawRow acc (zip rowBases grid)
        where
          drawRow (by, cells) a0 =
            foldr (drawCell (oy + twip64ToPt by)) a0 (zip [0..] cells)
          drawCell cy (j, cell) a0 =
            let cx0 = colXs !! j
                cw  = colWs !! j
                dx = case colAl j of
                       AlLeft  -> cx0
                       AlRight -> cx0 + cw - mbW cell
                       _       -> cx0 + (cw - mbW cell) `div` 2
            in mbDraw cell (ox + twip64ToPt dx) cy a0
      asc = max 0 (negate yTop)
      desc = max 0 (totalH - asc)
  return (mkBox totalW asc desc draw AOrd False False)

------------------------------------------------------------------------------
-- Equation Arrays (m:eqArr)

layoutEqArr :: LayEnv -> TeXStyle -> Int -> [[MathNode]] -> LM MathBox
layoutEqArr env st d rows = do
  let mm = mathMetrics (leKit env) (leBase env) st
      em = mmEm mm
      cappedRows = take maxEqArrRows rows
      splitRows = map (take maxMatrixCols . splitAtAlign) cappedRows
      maxSegs = maximum (0 : map length splitRows)
  if maxSegs <= 1
    then do
      -- Plain stacked rows, aligned per equation justification.
      lineBoxes <- mapMWhileLayFuel (layoutRow env st d) cappedRows
      let w = maximum (0 : map mbW lineBoxes)
          rowGap = (em * 35) `div` 100
          minAsc = (em * 70) `div` 100
          minDesc = (em * 25) `div` 100
          rMets = [ (max minAsc (mbAsc b), max minDesc (mbDesc b)) | b <- lineBoxes ]
          totalH = sum [ a + b | (a, b) <- rMets ] + fromIntegral (max 0 (length lineBoxes - 1)) * rowGap
          yTop = negate (mmAxis mm + totalH `div` 2)
          bases = placeR yTop rMets
          placeR _ [] = []
          placeR y ((a, b) : rest) = (y + a) : placeR (y + a + b + rowGap) rest
          draw ox oy acc = foldr step acc (zip bases lineBoxes)
            where
              step (by, b) a0 =
                let dx = case leJc env of
                           MjLeft  -> 0
                           MjRight -> w - mbW b
                           _       -> (w - mbW b) `div` 2
                in mbDraw b (ox + twip64ToPt dx) (oy + twip64ToPt by) a0
          asc = max 0 (negate yTop)
          desc = max 0 (totalH - asc)
      return (mkBox w asc desc draw AOrd False False)
    else do
      -- Aligned columns at '&' (MAlign): even columns right-aligned, odd columns
      -- left-aligned right at the alignment point; extra gap between pairs.
      segGrid <- mapMWhileLayFuel (mapMWhileLayFuel (layoutRow env st d)) splitRows
      let nCols = min maxMatrixCols maxSegs
          -- Add natural math spacing before odd columns starting with ARel/ABin.
          padGrid = map (padSegs mm st) segGrid
          colW j = maximum (0 : [ mbW (r !! j) | r <- padGrid, j < length r ])
          colWs = [ colW j | j <- [0 .. nCols - 1] ]
          pairGap = (em * 120) `div` 100
          colGapAfter j = if odd j && j + 1 < nCols then pairGap else 0
          colXs = scanl (\x (j, w) -> clampTwip64 (x + w + colGapAfter j)) 0 (zip [0..] colWs)
          totalW = sum colWs + sum [ colGapAfter j | j <- [0 .. nCols - 1] ]
          rowGap = (em * 35) `div` 100
          minAsc = (em * 70) `div` 100
          minDesc = (em * 25) `div` 100
          rMets = [ (max minAsc (maximum (0 : map mbAsc r)), max minDesc (maximum (0 : map mbDesc r)))
                  | r <- padGrid ]
          totalH = sum [ a + b | (a, b) <- rMets ] + fromIntegral (max 0 (length padGrid - 1)) * rowGap
          yTop = negate (mmAxis mm + totalH `div` 2)
          bases = placeR yTop rMets
          placeR _ [] = []
          placeR y ((a, b) : rest) = (y + a) : placeR (y + a + b + rowGap) rest
          draw ox oy acc = foldr drawRow acc (zip bases padGrid)
            where
              drawRow (by, segs) a0 =
                foldr (drawSeg (oy + twip64ToPt by)) a0 (zip [0..] segs)
              drawSeg cy (j, seg) a0
                | j >= nCols = a0
                | otherwise =
                    let cx0 = colXs !! j
                        cw = colWs !! j
                        dx = if even j then cx0 + cw - mbW seg else cx0
                    in mbDraw seg (ox + twip64ToPt dx) cy a0
          asc = max 0 (negate yTop)
          desc = max 0 (totalH - asc)
      return (mkBox totalW asc desc draw AOrd False False)

splitAtAlign :: [MathNode] -> [[MathNode]]
splitAtAlign = go []
  where
    go cur [] = [reverse cur]
    go cur (MAlign : rest) = reverse cur : go [] rest
    go cur (x : rest) = go (x : cur) rest

padSegs :: MathMetrics -> TeXStyle -> [MathBox] -> [MathBox]
padSegs mm st = zipWith pad [0 :: Int ..]
  where
    pad j b
      | odd j && mbW b > 0 =
          let sp = atomSpace mm st AOrd (mbFirstAtom b)
          in if sp > 0 then shiftHoriz sp b else b
      | otherwise = b

------------------------------------------------------------------------------
-- Accents (m:acc)

layoutAcc :: LayEnv -> TeXStyle -> Int -> Char -> [MathNode] -> LM MathBox
layoutAcc env st d ch baseNodes = do
  let mm = mathMetrics (leKit env) (leBase env) st
      em = mmEm mm
      emPt = twip64ToPt em
      theta = mmRuleThick mm
      thPt = twip64ToPt theta
      col = leColor env
  baseB <- layoutRow env (cramp st) d baseNodes
  let bw = max (em `div` 3) (mbW baseB)
      bwPt = twip64ToPt bw
      gap = max ((theta * 3) `div` 2) ((em * 9) `div` 100)
      baseTopY = negate (max (mmXHeight mm) (mbAsc baseB))
      accBotY = baseTopY - gap
      accBotPt = twip64ToPt accBotY
      stAcc = defaultStroke { ssWidth = thPt, ssCap = CapRound, ssJoin = JoinRound }
      paint = PSolid col
  case classifyAccent ch of
    AccHat ->
      let hPt = min (0.28 * emPt) (max (0.14 * emPt) (0.16 * bwPt))
          wPt = min bwPt (max (0.45 * emPt) (bwPt * 0.92))
          x0 = (twip64ToPt (mbW baseB) - wPt) / 2
          xMid = x0 + wPt / 2
          x1 = x0 + wPt
          yB = accBotPt
          yT = yB - hPt
          p = [ MoveTo (Pt x0 yB), LineTo (Pt xMid yT), LineTo (Pt x1 yB) ]
          asc = max (mbAsc baseB) (ptToTwip64 (negate (yT - thPt * 0.5)))
          draw ox oy acc =
            mbDraw baseB ox oy (CStroke (translateA ox oy) stAcc paint p : acc)
      in return (mkBox (mbW baseB) asc (mbDesc baseB) draw AOrd False False)

    AccCheck ->
      let hPt = min (0.28 * emPt) (max (0.14 * emPt) (0.16 * bwPt))
          wPt = min bwPt (max (0.45 * emPt) (bwPt * 0.92))
          x0 = (twip64ToPt (mbW baseB) - wPt) / 2
          xMid = x0 + wPt / 2
          x1 = x0 + wPt
          yB = accBotPt
          yT = yB - hPt
          p = [ MoveTo (Pt x0 yT), LineTo (Pt xMid yB), LineTo (Pt x1 yT) ]
          asc = max (mbAsc baseB) (ptToTwip64 (negate (yT - thPt * 0.5)))
          draw ox oy acc =
            mbDraw baseB ox oy (CStroke (translateA ox oy) stAcc paint p : acc)
      in return (mkBox (mbW baseB) asc (mbDesc baseB) draw AOrd False False)

    AccTilde ->
      let hPt = min (0.20 * emPt) (max (0.11 * emPt) (0.10 * bwPt))
          wPt = min bwPt (max (0.48 * emPt) (bwPt * 0.94))
          x0 = (twip64ToPt (mbW baseB) - wPt) / 2
          x1 = x0 + wPt
          yM = accBotPt - hPt * 0.5
          p = [ MoveTo (Pt x0 (yM + 0.35 * hPt))
              , CubicTo (Pt (x0 + 0.33 * wPt) (yM - 0.9 * hPt))
                        (Pt (x0 + 0.67 * wPt) (yM + 0.9 * hPt))
                        (Pt x1 (yM - 0.35 * hPt)) ]
          asc = max (mbAsc baseB) (ptToTwip64 (negate (yM - 0.6 * hPt - thPt * 0.5)))
          draw ox oy acc =
            mbDraw baseB ox oy (CStroke (translateA ox oy) stAcc paint p : acc)
      in return (mkBox (mbW baseB) asc (mbDesc baseB) draw AOrd False False)

    AccBar ->
      let wPt = max (0.42 * emPt) bwPt
          x0 = (twip64ToPt (mbW baseB) - wPt) / 2
          yT = accBotPt - thPt
          asc = max (mbAsc baseB) (ptToTwip64 (negate yT))
          draw ox oy acc =
            mbDraw baseB ox oy (CFill (translateA ox oy) NonZero paint (rectPath x0 yT wPt thPt) : acc)
      in return (mkBox (mbW baseB) asc (mbDesc baseB) draw AOrd False False)

    AccVec ->
      let wPt = max (0.50 * emPt) bwPt
          x0 = (twip64ToPt (mbW baseB) - wPt) / 2
          x1 = x0 + wPt
          headH = max (1.8 * thPt) (0.09 * emPt)
          headW = headH * 1.4
          yM = accBotPt - headH
          shaft = [ MoveTo (Pt x0 yM), LineTo (Pt x1 yM) ]
          head  = [ MoveTo (Pt (x1 - headW) (yM - headH))
                  , LineTo (Pt x1 yM)
                  , LineTo (Pt (x1 - headW) (yM + headH)) ]
          asc = max (mbAsc baseB) (ptToTwip64 (negate (yM - headH - thPt * 0.5)))
          draw ox oy acc =
            mbDraw baseB ox oy
              (CStroke (translateA ox oy) stAcc paint shaft
               : CStroke (translateA ox oy) stAcc paint head : acc)
      in return (mkBox (mbW baseB) asc (mbDesc baseB) draw AOrd False False)

    AccLeftVec ->
      let wPt = max (0.50 * emPt) bwPt
          x0 = (twip64ToPt (mbW baseB) - wPt) / 2
          x1 = x0 + wPt
          headH = max (1.8 * thPt) (0.09 * emPt)
          headW = headH * 1.4
          yM = accBotPt - headH
          shaft = [ MoveTo (Pt x0 yM), LineTo (Pt x1 yM) ]
          head  = [ MoveTo (Pt (x0 + headW) (yM - headH))
                  , LineTo (Pt x0 yM)
                  , LineTo (Pt (x0 + headW) (yM + headH)) ]
          asc = max (mbAsc baseB) (ptToTwip64 (negate (yM - headH - thPt * 0.5)))
          draw ox oy acc =
            mbDraw baseB ox oy
              (CStroke (translateA ox oy) stAcc paint shaft
               : CStroke (translateA ox oy) stAcc paint head : acc)
      in return (mkBox (mbW baseB) asc (mbDesc baseB) draw AOrd False False)

    AccDots n ->
      let r = max (0.7 * thPt) (0.045 * emPt)
          sp = r * 3.2
          cx = twip64ToPt (mbW baseB) / 2
          cy = accBotPt - r
          offsets = [ (fromIntegral i - fromIntegral (n - 1) / 2.0) * sp | i <- [0 .. n - 1] ]
          asc = max (mbAsc baseB) (ptToTwip64 (negate (cy - r)))
          draw ox oy acc =
            let shifted = [ CFill (translateA ox oy) NonZero paint (circlePath (cx + dx) cy r) | dx <- offsets ]
            in mbDraw baseB ox oy (shifted ++ acc)
      in return (mkBox (mbW baseB) asc (mbDesc baseB) draw AOrd False False)

    AccGlyph gc -> do
      g <- spendGlyphs 1
      if g <= 0
        then return baseB
        else do
          let kit = leKit env
              rp = (leBase env) { rpSizeHp = styleSizeHp (rpSizeHp (leBase env)) st, rpBold = False, rpItalic = False }
              accB = measureTextBox kit rp (T.singleton gc) AOrd True False
              w = max (mbW baseB) (mbW accB)
              baseX = (w - mbW baseB) `div` 2
              accX = (w - mbW accB) `div` 2
              accBaseY = accBotY - mbDesc accB
              asc = max (mbAsc baseB) (mbAsc accB - accBaseY)
              draw ox oy acc =
                mbDraw baseB (ox + twip64ToPt baseX) oy
                  (mbDraw accB (ox + twip64ToPt accX) (oy + twip64ToPt accBaseY) acc)
          return (mkBox w asc (mbDesc baseB) draw AOrd False False)

data AccentKind
  = AccHat | AccCheck | AccTilde | AccBar | AccVec | AccLeftVec | AccDots !Int | AccGlyph !Char

classifyAccent :: Char -> AccentKind
classifyAccent c = case c of
  '\x0302' -> AccHat;   '^'      -> AccHat;   '\x02c6' -> AccHat
  '\x030c' -> AccCheck; '\x02c7' -> AccCheck
  '\x0303' -> AccTilde; '~'      -> AccTilde; '\x02dc' -> AccTilde
  '\x0304' -> AccBar;   '\x0305' -> AccBar;   '\x00af' -> AccBar;   '\x203e' -> AccBar
  '\x20d7' -> AccVec;   '\x2192' -> AccVec
  '\x20d6' -> AccLeftVec; '\x2190' -> AccLeftVec
  '\x0307' -> AccDots 1; '\x02d9' -> AccDots 1
  '\x0308' -> AccDots 2; '\x00a8' -> AccDots 2
  '\x20db' -> AccDots 3
  _        -> AccGlyph c

circlePath :: Double -> Double -> Double -> Path
circlePath cx cy r =
  let k = 0.55228475 * r
  in [ MoveTo (Pt (cx + r) cy)
     , CubicTo (Pt (cx + r) (cy + k)) (Pt (cx + k) (cy + r)) (Pt cx (cy + r))
     , CubicTo (Pt (cx - k) (cy + r)) (Pt (cx - r) (cy + k)) (Pt (cx - r) cy)
     , CubicTo (Pt (cx - r) (cy - k)) (Pt (cx - k) (cy - r)) (Pt cx (cy - r))
     , CubicTo (Pt (cx + k) (cy - r)) (Pt (cx + r) (cy - k)) (Pt (cx + r) cy)
     , ClosePath ]

------------------------------------------------------------------------------
-- Over/Under Bar (m:bar), Border Box (m:borderBox), Function (m:func),
-- Limits (m:limLow / m:limUpp), Group Char (m:groupChr), Phantom (m:phant)

layoutBar :: LayEnv -> TeXStyle -> Int -> MathVPos -> [MathNode] -> LM MathBox
layoutBar env st d pos baseNodes = do
  let mm = mathMetrics (leKit env) (leBase env) st
      theta = mmRuleThick mm
      gap = theta * 3
      col = leColor env
  baseB <- layoutRow env (case pos of MvTop -> cramp st; MvBottom -> st) d baseNodes
  let w = mbW baseB
      wPt = twip64ToPt w
      thPt = twip64ToPt theta
  case pos of
    MvTop ->
      let barTopY = negate (mbAsc baseB + gap + theta)
          asc = mbAsc baseB + gap + theta + theta
          draw ox oy acc =
            let barCmd = [ CFill identityA NonZero (PSolid col) (rectPath ox (oy + twip64ToPt barTopY) wPt thPt)
                         | w > 0 ]
            in mbDraw baseB ox oy (barCmd ++ acc)
      in return (mkBox w asc (mbDesc baseB) draw AOrd False False)
    MvBottom ->
      let barTopY = mbDesc baseB + gap
          desc = mbDesc baseB + gap + theta + theta
          draw ox oy acc =
            let barCmd = [ CFill identityA NonZero (PSolid col) (rectPath ox (oy + twip64ToPt barTopY) wPt thPt)
                         | w > 0 ]
            in mbDraw baseB ox oy (barCmd ++ acc)
      in return (mkBox w (mbAsc baseB) desc draw AOrd False False)

layoutBorderBox :: LayEnv -> TeXStyle -> Int -> BorderBoxProps -> [MathNode] -> LM MathBox
layoutBorderBox env st d props baseNodes = do
  let mm = mathMetrics (leKit env) (leBase env) st
      em = mmEm mm
      padH = (em * 20) `div` 100
      padV = (em * 15) `div` 100
      thPt = twip64ToPt (mmRuleThick mm)
      col = leColor env
      stroke = defaultStroke { ssWidth = thPt, ssCap = CapSquare }
      paint = PSolid col
  baseB <- layoutRow env st d baseNodes
  let totalW = clampTwip64 (mbW baseB + 2 * padH)
      asc = clampTwip64 (mbAsc baseB + padV)
      desc = clampTwip64 (mbDesc baseB + padV)
      wPt = twip64ToPt totalW
      yT = negate (twip64ToPt asc)
      yB = twip64ToPt desc
      yM = (yT + yB) / 2
      xM = wPt / 2
      lineCmds ox oy =
        let seg a b = CStroke identityA stroke paint [MoveTo a, LineTo b]
            x0 = ox; x1 = ox + wPt
            yt = oy + yT; yb = oy + yB; ym = oy + yM; xm = ox + xM
        in [ seg (Pt x0 yt) (Pt x1 yt) | not (mbxHideTop props) ]
        ++ [ seg (Pt x0 yb) (Pt x1 yb) | not (mbxHideBottom props) ]
        ++ [ seg (Pt x0 yt) (Pt x0 yb) | not (mbxHideLeft props) ]
        ++ [ seg (Pt x1 yt) (Pt x1 yb) | not (mbxHideRight props) ]
        ++ [ seg (Pt x0 ym) (Pt x1 ym) | mbxStrikeH props ]
        ++ [ seg (Pt xm yt) (Pt xm yb) | mbxStrikeV props ]
        ++ [ seg (Pt x0 yb) (Pt x1 yt) | mbxStrikeBLTR props ]
        ++ [ seg (Pt x0 yt) (Pt x1 yb) | mbxStrikeTLBR props ]
      draw ox oy acc =
        mbDraw baseB (ox + twip64ToPt padH) oy (lineCmds ox oy ++ acc)
  return (mkBox totalW asc desc draw AOrd False False)

layoutFunc :: LayEnv -> TeXStyle -> Int -> [MathNode] -> [MathNode] -> LM MathBox
layoutFunc env st d fnameNodes argNodes = do
  let mm = mathMetrics (leKit env) (leBase env) st
      fnEnv = env { leInFuncName = True }
  fnB <- layoutRow fnEnv st d fnameNodes
  argB <- layoutRow env st d argNodes
  let fnOp = fnB { mbFirstAtom = AOp, mbLastAtom = AOp }
  if null argNodes
    then return fnOp
    else return (packRow mm st [fnOp, argB])

layoutLim :: LayEnv -> TeXStyle -> Int -> MathVPos -> [MathNode] -> [MathNode] -> LM MathBox
layoutLim env st d pos baseNodes limNodes = do
  let mm = mathMetrics (leKit env) (leBase env) st
  baseB <- layoutRow env st d baseNodes
  limB <- layoutRow env (case pos of MvBottom -> subStyle st; MvTop -> supStyle st) d limNodes
  let gap = max ((mmEm mm * 10) `div` 100) ((mmRuleThick mm * 5) `div` 2)
      w = max (mbW baseB) (mbW limB)
      baseX = (w - mbW baseB) `div` 2
      limX = (w - mbW limB) `div` 2
  case pos of
    MvBottom ->
      let limBaseY = mbDesc baseB + gap + mbAsc limB
          desc = max (mbDesc baseB) (limBaseY + mbDesc limB)
          draw ox oy acc =
            mbDraw baseB (ox + twip64ToPt baseX) oy
              (mbDraw limB (ox + twip64ToPt limX) (oy + twip64ToPt limBaseY) acc)
      in return (MathBox w (mbAsc baseB) desc draw (mbFirstAtom baseB) (mbLastAtom baseB) False False)
    MvTop ->
      let limBaseY = negate (mbAsc baseB + gap + mbDesc limB)
          asc = max (mbAsc baseB) (mbAsc limB - limBaseY)
          draw ox oy acc =
            mbDraw baseB (ox + twip64ToPt baseX) oy
              (mbDraw limB (ox + twip64ToPt limX) (oy + twip64ToPt limBaseY) acc)
      in return (MathBox w asc (mbDesc baseB) draw (mbFirstAtom baseB) (mbLastAtom baseB) False False)

layoutGroupChr :: LayEnv -> TeXStyle -> Int -> Char -> MathVPos -> MathVPos -> [MathNode] -> LM MathBox
layoutGroupChr env st d ch pos vJc contentNodes = do
  let mm = mathMetrics (leKit env) (leBase env) st
      em = mmEm mm
      emPt = twip64ToPt em
      thPt = twip64ToPt (mmRuleThick mm)
      col = leColor env
  baseB <- layoutRow env st d contentNodes
  let w = max (em `div` 2) (mbW baseB)
      wPt = twip64ToPt w
      gap = (em * 10) `div` 100
      braceH = (em * 34) `div` 100
      -- When vertJc == pos, the brace sits at baseline and base shifts away;
      -- normally (vertJc /= pos), the base stays on the baseline.
      baseShiftDown = case (pos, vJc) of
        (MvBottom, MvBottom) -> negate (mbDesc baseB + gap + braceH)
        (MvTop, MvTop)       -> mbAsc baseB + gap + braceH
        _                    -> 0
      baseX = (w - mbW baseB) `div` 2
      -- Vertical band [chrTopY, chrBotY] of the horizontal brace/bracket/arrow
      (chrTopY, chrBotY) = case pos of
        MvTop ->
          let bot = baseShiftDown - mbAsc baseB - gap
          in (bot - braceH, bot)
        MvBottom ->
          let top = baseShiftDown + mbDesc baseB + gap
          in (top, top + braceH)
      asc = max (max 0 (mbAsc baseB - baseShiftDown)) (max 0 (negate chrTopY))
      desc = max (max 0 (mbDesc baseB + baseShiftDown)) (max 0 chrBotY)
      drawChr ox oy = drawHorizGroupChr col emPt thPt ch pos wPt (oy + twip64ToPt chrTopY) (oy + twip64ToPt chrBotY) ox
      draw ox oy acc =
        mbDraw baseB (ox + twip64ToPt baseX) (oy + twip64ToPt baseShiftDown) (drawChr ox oy ++ acc)
  return (mkBox w asc desc draw AOrd False False)

drawHorizGroupChr :: Color -> Double -> Double -> Char -> MathVPos -> Double -> Double -> Double -> Double -> [Cmd]
drawHorizGroupChr col emPt thPt ch pos wPt yTop yBot ox =
  let h = max 1.0 (yBot - yTop)
      yMid = (yTop + yBot) / 2
      x0 = ox
      x1 = ox + wPt
      xMid = ox + wPt / 2
      sw = max 0.45 thPt
      stRound = defaultStroke { ssWidth = sw, ssCap = CapRound, ssJoin = JoinRound }
      paint = PSolid col
      q = min (0.22 * wPt) (0.45 * emPt)
  in case ch of
       c | c == '\x23de' || (c == '{' && pos == MvTop) ->
         -- Overbrace (tip points UP at yTop, ends curl DOWN to yBot)
         let p = [ MoveTo (Pt x0 yBot)
                 , CubicTo (Pt x0 yMid) (Pt (x0 + 0.35 * q) yMid) (Pt (x0 + q) yMid)
                 , LineTo (Pt (xMid - q) yMid)
                 , CubicTo (Pt (xMid - 0.35 * q) yMid) (Pt xMid yMid) (Pt xMid yTop)
                 , CubicTo (Pt xMid yMid) (Pt (xMid + 0.35 * q) yMid) (Pt (xMid + q) yMid)
                 , LineTo (Pt (x1 - q) yMid)
                 , CubicTo (Pt (x1 - 0.35 * q) yMid) (Pt x1 yMid) (Pt x1 yBot) ]
         in [CStroke identityA stRound paint p]
       c | c == '\x23df' || (c == '}' && pos == MvBottom) ->
         -- Underbrace (tip points DOWN at yBot, ends curl UP to yTop)
         let p = [ MoveTo (Pt x0 yTop)
                 , CubicTo (Pt x0 yMid) (Pt (x0 + 0.35 * q) yMid) (Pt (x0 + q) yMid)
                 , LineTo (Pt (xMid - q) yMid)
                 , CubicTo (Pt (xMid - 0.35 * q) yMid) (Pt xMid yMid) (Pt xMid yBot)
                 , CubicTo (Pt xMid yMid) (Pt (xMid + 0.35 * q) yMid) (Pt (xMid + q) yMid)
                 , LineTo (Pt (x1 - q) yMid)
                 , CubicTo (Pt (x1 - 0.35 * q) yMid) (Pt x1 yMid) (Pt x1 yTop) ]
         in [CStroke identityA stRound paint p]
       '\x23b4' -> -- Overbracket ⎴
         let p = [ MoveTo (Pt x0 yBot), LineTo (Pt x0 yTop), LineTo (Pt x1 yTop), LineTo (Pt x1 yBot) ]
         in [CStroke identityA stRound paint p]
       '\x23b5' -> -- Underbracket ⎵
         let p = [ MoveTo (Pt x0 yTop), LineTo (Pt x0 yBot), LineTo (Pt x1 yBot), LineTo (Pt x1 yTop) ]
         in [CStroke identityA stRound paint p]
       '\x2192' -> -- →
         let hw = min (0.30 * wPt) (h * 0.9)
             p1 = [ MoveTo (Pt x0 yMid), LineTo (Pt x1 yMid) ]
             p2 = [ MoveTo (Pt (x1 - hw) yTop), LineTo (Pt x1 yMid), LineTo (Pt (x1 - hw) yBot) ]
         in [CStroke identityA stRound paint p1, CStroke identityA stRound paint p2]
       '\x2190' -> -- ←
         let hw = min (0.30 * wPt) (h * 0.9)
             p1 = [ MoveTo (Pt x0 yMid), LineTo (Pt x1 yMid) ]
             p2 = [ MoveTo (Pt (x0 + hw) yTop), LineTo (Pt x0 yMid), LineTo (Pt (x0 + hw) yBot) ]
         in [CStroke identityA stRound paint p1, CStroke identityA stRound paint p2]
       '\x2194' -> -- ↔
         let hw = min (0.25 * wPt) (h * 0.9)
             p1 = [ MoveTo (Pt x0 yMid), LineTo (Pt x1 yMid) ]
             p2 = [ MoveTo (Pt (x0 + hw) yTop), LineTo (Pt x0 yMid), LineTo (Pt (x0 + hw) yBot) ]
             p3 = [ MoveTo (Pt (x1 - hw) yTop), LineTo (Pt x1 yMid), LineTo (Pt (x1 - hw) yBot) ]
         in [CStroke identityA stRound paint p1, CStroke identityA stRound paint p2, CStroke identityA stRound paint p3]
       _ ->
         -- Default to over/underbrace according to pos.
         drawHorizGroupChr col emPt thPt (case pos of MvTop -> '\x23de'; MvBottom -> '\x23df') pos wPt yTop yBot ox

layoutPhantom :: LayEnv -> TeXStyle -> Int -> Bool -> Bool -> Bool -> Bool -> [MathNode] -> LM MathBox
layoutPhantom env st d shown zWid zAsc zDesc contentNodes = do
  b <- layoutRow env st d contentNodes
  return MathBox
    { mbW          = if zWid then 0 else mbW b
    , mbAsc        = if zAsc then 0 else mbAsc b
    , mbDesc       = if zDesc then 0 else mbDesc b
    , mbDraw       = if shown then mbDraw b else \_ _ acc -> acc
    , mbFirstAtom  = mbFirstAtom b
    , mbLastAtom   = mbLastAtom b
    , mbSingleChar = mbSingleChar b
    , mbItalicEnd  = mbItalicEnd b
    }
