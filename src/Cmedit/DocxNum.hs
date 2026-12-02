{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# OPTIONS_GHC -fno-omit-yields #-}
{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE OverloadedStrings #-}
-- | List numbering of a Word package (plan 0043 §3.1, workstream A):
-- @word\/numbering.xml@ read into definitions, and the counters run in
-- document order to give each list paragraph its finished label.
--
-- __Numbering depends on document order alone__, never on layout, which is
-- why the parser can finish every label ("2.1.", "(c)", "iv.") as it
-- streams the body, and why pagination needs no counters.
--
-- The model, in OOXML's terms:
--
-- * An @w:abstractNum@ defines up to nine levels (@w:lvl@: start value,
--   number format, level text with @%1@…@%9@ placeholders, justification,
--   suffix, indents and tab, run properties, restart rule, legal
--   numbering). It may instead /link/ to a numbering style
--   (@w:numStyleLink@), whose @w:numPr@ names the instance that really
--   defines the levels; links are followed with a visited set and
--   'maxStyleDepth' (plan §7).
-- * A @w:num@ is an instance that paragraphs refer to (@w:numId@); it names
--   its abstract definition and may override a level's start
--   (@w:startOverride@) or the whole level.
-- * __Counters belong to the abstract definition__: two instances of one
--   definition continue one sequence (Word's behaviour), except that an
--   instance with a start override restarts the overridden levels the
--   first time it is used.
module Cmedit.DocxNum
  ( Level(..)
  , Abstract(..)
  , NumInst(..)
  , Numbering(..)
  , emptyNumbering
  , parseNumbering
  , NumState(..)
  , emptyNumState
  , LabelInfo(..)
  , numLabel
  , levelForStyle
  ) where

import qualified Data.IntMap.Strict as IM
import qualified Data.IntSet as IS
import Data.List (foldl')
import qualified Data.Map.Strict as M
import Data.Maybe (fromMaybe)
import qualified Data.Set as S
import Data.Text (Text)
import qualified Data.Text as T

import Cmedit.DocModel
import Cmedit.DocxStyle
import Cmedit.XmlNs

-- | One numbering level.
data Level = Level
  { lvStart    :: !Int
  , lvFmt      :: !NumFmt
  , lvFmtKnown :: !Bool          -- ^ The model has the format (otherwise it is shown as decimal).
  , lvText     :: !Text          -- ^ @w:lvlText@ (empty when absent or null).
  , lvJc       :: !Align
  , lvSuff     :: !LabelSuffix
  , lvPPr      :: !PPr           -- ^ The level's indents and tab stop.
  , lvRPr      :: !RPr           -- ^ The label's run properties.
  , lvRestart  :: !(Maybe Int)   -- ^ @w:lvlRestart@ (1-based level; 0 = never).
  , lvLegal    :: !Bool          -- ^ @w:isLgl@: every placeholder in decimal.
  , lvPStyle   :: !(Maybe Text)  -- ^ @w:pStyle@: the paragraph style bound to this level.
  , lvPicture  :: !Bool          -- ^ @w:lvlPicBulletId@: a picture bullet (shown as its text).
  } deriving (Eq, Show)

defaultLevel :: Level
defaultLevel = Level 0 NfDecimal True T.empty AlLeft SuffixTab emptyPPr emptyRPr Nothing False Nothing False

data Abstract = Abstract
  { abLevels   :: !(IM.IntMap Level)
  , abNumStyle :: !(Maybe Text)   -- ^ @w:numStyleLink@.
  } deriving (Eq, Show)

data NumInst = NumInst
  { niAbs       :: !Int
  , niStarts    :: !(IM.IntMap Int)     -- ^ @w:startOverride@ by level.
  , niLevels    :: !(IM.IntMap Level)   -- ^ Whole-level overrides.
  } deriving (Eq, Show)

data Numbering = Numbering
  { nbAbs  :: !(IM.IntMap Abstract)
  , nbNums :: !(IM.IntMap NumInst)
  } deriving (Eq, Show)

emptyNumbering :: Numbering
emptyNumbering = Numbering IM.empty IM.empty

-- Definitions one part may hold (a real one has a few dozen).
maxNumDefs :: Int
maxNumDefs = 16384

-- | Read @w:numbering@ with the theme for the levels' colours.
parseNumbering :: Theme -> Element -> Numbering
parseNumbering th root =
  let abss = IM.fromListWith (\_ old -> old)
        [ (i, Abstract (levels a) (fmap (T.copy . T.strip) (childVal NsW "numStyleLink" a)))
        | a <- take maxNumDefs (children NsW "abstractNum" root)
        , Just i <- [attr NsW "abstractNumId" a >>= readInt] ]
      nums = IM.fromListWith (\_ old -> old)
        [ (i, NumInst ab (IM.fromList starts) (IM.fromList lvls))
        | n <- take maxNumDefs (children NsW "num" root)
        , Just i <- [attr NsW "numId" n >>= readInt]
        , Just ab <- [childVal NsW "abstractNumId" n >>= readInt]
        , let ovs = [ (l, o) | o <- children NsW "lvlOverride" n
                             , Just l <- [attr NsW "ilvl" o >>= readInt], l >= 0, l <= 8 ]
              starts = [ (l, s) | (l, o) <- ovs, Just s <- [childVal NsW "startOverride" o >>= readInt] ]
              lvls = [ (l, level lv) | (l, o) <- ovs, Just lv <- [child NsW "lvl" o] ] ]
  in Numbering abss nums
  where
    levels a = IM.fromListWith (\_ old -> old)
      [ (l, level lv) | lv <- children NsW "lvl" a
                      , Just l <- [attr NsW "ilvl" lv >>= readInt], l >= 0, l <= 8 ]
    level lv =
      let (fmt, known) = case childVal NsW "numFmt" lv of
            Just "custom" -> case child NsW "numFmt" lv >>= ownAttr "format" of
              Just f | "0" `T.isPrefixOf` T.strip f -> (NfDecimalZero, True)
              _ -> (NfDecimal, True)
            Just v -> readNumFmt v
            Nothing -> (NfDecimal, True)
          txt = case child NsW "lvlText" lv of
            Just t | maybe False (readOnOff . Just) (ownAttr "null" t) -> T.empty
                   | otherwise -> T.copy (T.take 256 (fromMaybe T.empty (valOf t)))
            Nothing -> T.empty
      in defaultLevel
           { lvStart = maybe 1 (max 0 . min 32767) (childVal NsW "start" lv >>= readInt)
           , lvFmt = fmt, lvFmtKnown = known, lvText = txt
           , lvJc = case childVal NsW "lvlJc" lv of
               Just "center" -> AlCenter
               Just "right" -> AlRight
               Just "end" -> AlRight
               _ -> AlLeft
           , lvSuff = case childVal NsW "suff" lv of
               Just "space" -> SuffixSpace
               Just "nothing" -> SuffixNothing
               _ -> SuffixTab
           , lvPPr = maybe emptyPPr (readPPr th) (child NsW "pPr" lv)
           , lvRPr = maybe emptyRPr (readRPr th) (child NsW "rPr" lv)
           , lvRestart = childVal NsW "lvlRestart" lv >>= readInt
           , lvLegal = maybe False (readOnOff . valOf) (child NsW "isLgl" lv)
           , lvPStyle = fmap (T.copy . T.strip) (childVal NsW "pStyle" lv)
           , lvPicture = maybe False (const True) (child NsW "lvlPicBulletId" lv) }

-- | The counters, threaded through a story in document order.
data NumState = NumState
  { nsCounters :: !(M.Map Int (IM.IntMap Int))   -- ^ By abstract id, the last value of each level.
  , nsUsed     :: !IS.IntSet                      -- ^ Instances already used (their start overrides applied).
  } deriving (Eq, Show)

emptyNumState :: NumState
emptyNumState = NumState M.empty IS.empty

-- | A finished label and what the paragraph takes from its level.
data LabelInfo = LabelInfo
  { liText   :: !Text
  , liLevel  :: !Int
  , liPPr    :: !PPr      -- ^ The level's indents and tab (merged by the caller between the style and the direct properties).
  , liRPr    :: !RPr      -- ^ The label's run properties (over the paragraph mark's).
  , liSuffix :: !LabelSuffix
  , liAlign  :: !Align
  , liNotes  :: ![String]
  } deriving (Eq, Show)

-- An instance resolved through numbering-style links to the abstract
-- definition that holds the levels: its id and its levels with the
-- instance's whole-level overrides applied.
resolveInst :: Styles -> Numbering -> Int -> Maybe (Int, IM.IntMap Level, NumInst)
resolveInst st nb numId = do
  inst <- IM.lookup numId (nbNums nb)
  (absId, ab) <- follow S.empty (0 :: Int) (niAbs inst)
  Just (absId, IM.union (niLevels inst) (abLevels ab), inst)
  where
    follow seen d absId = do
      ab <- IM.lookup absId (nbAbs nb)
      case abNumStyle ab of
        Just sty | d < maxStyleDepth, not (S.member sty seen)
                 , Just n <- pNumId (esP (effStyle st sty))
                 , Just inst' <- IM.lookup n (nbNums nb)
                 , niAbs inst' /= absId ->
                     case follow (S.insert sty seen) (d + 1) (niAbs inst') of
                       Just r -> Just r
                       Nothing -> Just (absId, ab)
        _ -> Just (absId, ab)

-- | The level a paragraph style is bound to in an instance (a level whose
-- @w:pStyle@ names it), for a paragraph whose @w:numPr@ gives no @w:ilvl@.
levelForStyle :: Styles -> Numbering -> Int -> Text -> Maybe Int
levelForStyle st nb numId sty = do
  (_, lvls, _) <- resolveInst st nb numId
  case [ l | (l, lv) <- IM.toList lvls, lvPStyle lv == Just sty ] of
    (l : _) -> Just l
    [] -> Nothing

-- | The label of a paragraph numbered @numId@ at level @ilvl@, advancing
-- the counters. 'Nothing' (state unchanged) for @numId@ 0, an unknown
-- instance or a level the definition does not have.
numLabel :: Styles -> Numbering -> NumState -> Int -> Int -> (Maybe LabelInfo, NumState)
numLabel st nb ns numId ilvl0
  | numId <= 0 = (Nothing, ns)
  | otherwise = case resolveInst st nb numId of
      Nothing -> (Nothing, ns)
      Just (absId, lvls, inst) -> case IM.lookup ilvl lvls of
        Nothing -> (Nothing, ns)
        Just lv ->
          let startOf l = case IM.lookup l (niStarts inst) of
                Just s -> s
                Nothing -> maybe 1 lvStart (IM.lookup l lvls)
              firstUse = not (IS.member numId (nsUsed ns))
              cs0 = M.findWithDefault IM.empty absId (nsCounters ns)
              cs1 = if firstUse then foldl' (flip IM.delete) cs0 (IM.keys (niStarts inst)) else cs0
              value = maybe (startOf ilvl) (+ 1) (IM.lookup ilvl cs1)
              restarts l = case IM.lookup l lvls >>= lvRestart of
                Nothing -> True
                Just 0 -> False
                Just r -> ilvl <= r - 1
              cs2 = IM.filterWithKey (\l _ -> l <= ilvl || not (restarts l)) (IM.insert ilvl value cs1)
              valueAt l = fromMaybe (startOf l) (IM.lookup l cs2)
              fmtAt l = if lvLegal lv then NfDecimal else maybe NfDecimal lvFmt (IM.lookup l lvls)
              txt = render (lvText lv) (\l -> formatNumber (fmtAt l) (valueAt l))
              notes = [ "some list number formats are shown as decimal" | not (lvFmtKnown lv) ]
                   ++ [ "picture bullets are shown as text" | lvPicture lv ]
              ns' = ns { nsCounters = M.insert absId cs2 (nsCounters ns)
                       , nsUsed = IS.insert numId (nsUsed ns) }
          in ( Just (LabelInfo txt ilvl (lvPPr lv) (lvRPr lv) (lvSuff lv) (lvJc lv) notes), ns' )
  where
    ilvl = max 0 (min 8 ilvl0)
    -- "%1." with level 0's number, and so on; a % not followed by 1-9 is kept.
    render t f = T.copy (T.concat (go (T.unpack t)))
      where
        go ('%' : d : r) | d >= '1' && d <= '9' = f (fromEnum d - fromEnum '1') : go r
        go (c : r) = let (lit, rest) = break (== '%') r in T.pack (c : lit) : go rest
        go [] = []
