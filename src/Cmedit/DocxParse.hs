{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# OPTIONS_GHC -fno-omit-yields #-}
{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE OverloadedStrings #-}
-- | A Word package to a resolved document model (plan 0043, workstream A):
-- the entry point the driver calls.
--
-- __'Package', 'docxPartsToRead' and the signature of 'parseDocx' are a
-- frozen contract__ (@docs\/plans\/completed\/0043-contracts.md@);
-- workstream A owns the body of 'parseDocx' and everything behind it
-- (@Cmedit.Opc@, @Cmedit.DocxStyle@, @Cmedit.DocxNum@).
--
-- __Who reads the archive.__ The parser is pure, so it cannot. The driver
-- (workstream G, inside the layout job) lists the archive, asks
-- 'docxPartsToRead' which members matter, reads those under the package
-- budgets, and hands the parser a 'Package': a pure lookup over what it
-- read. Media is never among them: the model names picture members and
-- the page job that paints a page decodes them.
module Cmedit.DocxParse
  ( Package(..)
  , emptyPackage
  , docxPartsToRead
  , docxPartsToReadWith
  , parseDocx
  , docxBodyPart
    -- * Object budget
  , maxDocChartPoints
  , maxDocShapes
  , maxDocChartXmlBytes
  , maxObjectPartBytes
    -- * The canonical paragraph ordinal
  , canonicalSkipped
  , canonicalParCount
  ) where

import Control.Monad (forM, unless, when)
import Control.Monad.State.Strict (State, evalState, get, gets, modify', put, runState)
import Data.Bits ((.&.), (.|.))
import qualified Data.ByteString as BS
import Data.Char (chr, digitToInt, isAsciiUpper, isHexDigit)
import Data.Foldable (toList)
import qualified Data.IntMap.Strict as IM
import qualified Data.IntSet as IS
import Data.List (foldl', sortOn)
import qualified Data.Map.Lazy as ML
import qualified Data.Map.Strict as M
import Data.Maybe (fromMaybe, isJust)
import Data.Sequence (Seq)
import qualified Data.Sequence as Seq
import qualified Data.Set as S
import Data.Text (Text)
import qualified Data.Text as T

import Cmedit.Chart (ChartParseEnv(..), parseChart)
import Cmedit.DocModel
import Cmedit.Docx (docxBodyResolve)
import Cmedit.DocxDraw (DrawParseEnv(..), VmlObject(..), parseDrawing, parsePicture, parseVml)
import Cmedit.DocxNum
import Cmedit.DocxStyle
import Cmedit.MathLayout (MathParseEnv(..), parseMath, parseMathPr)
import Cmedit.Opc
import Cmedit.Scene (Color(..))
import Cmedit.XmlNs


-- | An opened package, as the parser sees it.
data Package = Package
  { pkgMembers :: [Text]
      -- ^ Every member name in the archive's central directory, as written
      -- there (media included): what a relationship target is checked
      -- against before it may become an 'ImageRef'.
  , pkgRead    :: Text -> Maybe BS.ByteString
      -- ^ The inflated bytes of a member the driver read. 'Nothing' for a
      -- member that is absent, was not asked for ('docxPartsToRead'),
      -- failed to inflate, exceeds @Cmedit.Zip.maxMemberBytes@, or fell
      -- past the package budgets: __the driver enforces 'maxDocXmlBytes'
      -- (the sum of what it hands over) and 'maxDocParts' (how many
      -- members)__, reading in 'docxPartsToRead''s order and stopping at
      -- whichever is reached first. The parser treats every 'Nothing' the
      -- same way: that part's content becomes placeholders and a note,
      -- never a failed open.
  }

-- | A package with nothing in it.
emptyPackage :: Package
emptyPackage = Package [] (const Nothing)

-- | The members the driver should read for 'parseDocx', most important
-- first, at most 'maxDocParts': every @.xml@ and @.rels@ member except
-- those that can only be payload (under a @media@, @embeddings@, @fonts@ or
-- @customXml@ directory), ordered so that a budget cut loses the least:
-- the content types and package relationships, then the body and its
-- relationships, styles, numbering, settings, theme and font table, then
-- notes, headers and footers, then everything else (charts, diagrams) in
-- name order (past the cap, the first of those the directory lists).
--
-- A pure function of the member list, so the driver and the parser agree
-- on what was offered. (Following relationships to find parts would be
-- more exact, and is what the parser does with what it is given; listing
-- by name needs no parsing before the reads.)
--
-- __The body ranks right after the two package parts whatever it is
-- called.__ From names alone that is the part the shared resolver's path
-- heuristic picks (@word\/document.xml@), and failing it any top-level
-- part with relationships of its own that is not one of the known
-- auxiliary parts (a body renamed @word\/main.xml@). A driver that has
-- already read @_rels\/.rels@ and @[Content_Types].xml@ (the first two
-- members listed) can ask 'docxPartsToReadWith' for the exact order.
docxPartsToRead :: [Text] -> [Text]
docxPartsToRead names = docxPartsToReadWith names Nothing Nothing

-- | 'docxPartsToRead' given the bytes of @_rels\/.rels@ and
-- @[Content_Types].xml@ when they have been read: the body the shared
-- resolver of plan §4.3 chooses ('docxBodyResolve', the very one
-- 'parseDocx' will use) and its relationships rank third and fourth, so a
-- body by any name is never lost to the read caps. With 'Nothing' for both
-- it is 'docxPartsToRead'.
docxPartsToReadWith :: [Text] -> Maybe BS.ByteString -> Maybe BS.ByteString -> [Text]
docxPartsToReadWith names rels ct =
  -- The best 'maxDocParts' by rank, kept in a bounded set: one pass over
  -- the member list, and per member only slices and comparisons (a name is
  -- case-folded only if it has a capital letter), so a central directory
  -- of 400 000 names costs tens of milliseconds, not a sort of all of them.
  map snd (S.toAscList (fst (foldl' keep (S.empty, Nothing) names)))
  where
    -- The bounded set and its largest element (cached: most names of a
    -- huge directory are compared with it and rejected).
    keep (!acc, mx) n
      | not (xmlOrRels n) = (acc, mx)
      | otherwise =
          let l = norm n
          in if not (wanted l) then (acc, mx) else
               let x = (rank l, n)
               in if S.size acc < maxDocParts
                    then let acc' = S.insert x acc in (acc', Just (S.findMax acc'))
                    else case mx of
                      Just m | beats x m -> let acc' = S.insert x (S.deleteMax acc) in (acc', Just (S.findMax acc'))
                      _ -> (acc, mx)
    -- Once the set is full, a part of the last tier ("everything else")
    -- never displaces another of that tier: those are the first the
    -- directory lists, not the first by name, so a directory of 400 000
    -- such names is one comparison each instead of a churn of insertions.
    -- (Below the cap, which every real package is, the order is exactly
    -- by rank and name.)
    beats ((t, u, l), _) ((t', u', l'), _)
      | t /= t' = t < t'
      | t >= 8 = False
      | otherwise = (u, l) < (u', l')
    -- The suffix test on the name as written (a fold only when its last
    -- five characters have a capital).
    xmlOrRels n =
      let e5 = T.takeEnd 5 n
      in T.isSuffixOf ".xml" e5 || e5 == ".rels"
         || (T.any isAsciiUpper e5 && (T.isSuffixOf ".xml" (T.toLower e5) || T.toLower e5 == ".rels"))
    norm n = let s0 = T.dropWhile (== '/') n
             in if T.any isAsciiUpper s0 then T.toLower s0 else s0
    -- The parts that have relationships of their own (from the few .rels names).
    relSources = S.fromList [ unRels (T.dropEnd 5 (norm n)) | n <- names, isRels n ]
    isRels n = let e5 = T.takeEnd 5 n in e5 == ".rels" || (T.any isAsciiUpper e5 && T.toLower e5 == ".rels")
    body = fmap norm (docxBodyResolve names rels ct)
    bodyRels = fmap relsPartFor body
    wanted l =
      (".xml" `T.isSuffixOf` l || ".rels" `T.isSuffixOf` l)
      && not ("customxml/" `T.isPrefixOf` l)
      -- The payload directories are at least two levels deep, so a name
      -- with one slash needs no substring search.
      && (T.count "/" l < 2 || not (any (`T.isInfixOf` l) ["/media/", "/embeddings/", "/fonts/", "/customxml/"]))
    auxiliary base = any (`T.isPrefixOf` base)
      [ "styles", "numbering", "settings", "fonttable", "theme", "footnotes", "endnotes"
      , "header", "footer", "comments", "websettings", "people", "glossary", "item"
      , "customizations", "vbadata", "keymapcustomizations", "app.xml", "core.xml", "custom.xml" ]
    -- A body by another name: a part at most one directory deep, with
    -- relationships of its own, that is none of the known auxiliary parts.
    likelyBody l =
      S.member l relSources && ".xml" `T.isSuffixOf` l && T.count "/" l <= 1
      && not (auxiliary (snd (T.breakOnEnd "/" l)))
      && not ("docprops/" `T.isPrefixOf` l) && l /= "[content_types].xml"
    rank :: Text -> (Int, Int, Text)
    rank l =
      let base = T.takeWhileEnd (/= '/') l
          -- Most names of a huge directory are none of the named parts:
          -- decided by two first characters and two equalities, before the
          -- full chain of comparisons.
          plain = case (T.uncons base, T.uncons l) of
            (Just (b, _), Just (c, _)) ->
              not (namedInitial b) && c /= '[' && c /= '_' && c /= 'd' && c /= 'D'
              && not (".rels" `T.isSuffixOf` l) && Just l /= body && not (S.member l relSources)
            _ -> False
          tier :: (Int, Int)
          tier | plain = (8, 0)
               | l == "[content_types].xml" = (0, 0)
               | l == "_rels/.rels" = (1, 0)
               | Just l == body = (2, 0)
               | Just l == bodyRels = (3, 0)
               | base == "document.xml" = (2, 1)
               | base == "document.xml.rels" = (3, 1)
               | likelyBody l = (2, 2)
               | Just p <- T.stripSuffix ".rels" l, likelyBody (unRels p) = (3, 2)
               | base `elem` ["styles.xml", "numbering.xml", "settings.xml", "fonttable.xml"] = (4, 0)
               | "theme" `T.isPrefixOf` base = (4, 0)
               | "footnotes" `T.isPrefixOf` base || "endnotes" `T.isPrefixOf` base = (5, 0)
               | "header" `T.isPrefixOf` base || "footer" `T.isPrefixOf` base = (6, 0)
               | "docprops/" `T.isPrefixOf` l = (7, 0)
               | otherwise = (8, 0)
      in (fst tier, snd tier, l)
    -- The first letters of the named parts' file names (document, styles,
    -- settings, numbering, fontTable, footnotes, footer, theme, endnotes,
    -- header, comments, webSettings), either case.
    namedInitial ch = case ch of
      'd' -> True; 's' -> True; 'n' -> True; 'f' -> True; 't' -> True; 'e' -> True
      'h' -> True; 'c' -> True; 'w' -> True
      'D' -> True; 'S' -> True; 'N' -> True; 'F' -> True; 'T' -> True; 'E' -> True
      'H' -> True; 'C' -> True; 'W' -> True
      _ -> False
    -- "word/_rels/main.xml" (a .rels name less its suffix) to "word/main.xml".
    unRels p = case T.breakOnEnd "_rels/" p of
      (pre, rest) | not (T.null pre) -> T.dropEnd 6 pre <> rest
      _ -> p

-- | Parse a package into its resolved model.
--
-- The contract:
--
-- * __Total__: any 'Package', an empty one included, gives a model (with
--   notes saying what was missing). A package with no body part gives an
--   empty document and a note; whether to show the page view at all for
--   such a file is the driver's call.
-- * The result satisfies every invariant in "Cmedit.DocModel"'s Haddock
--   for 'DocModel', has been through 'forceDocModel', and retains nothing
--   of the package's bytes.
-- * __The body part is the one the reflow view reads__: both resolve it
--   with the shared resolver of plan §4.3 ('docxBodyPart': @_rels\/.rels@
--   first, then the content types, then @Cmedit.Docx.docxBodyMember@'s
--   path fallback), so a crafted archive cannot show one document in each
--   view.
-- * Work and memory are bounded by the bounds of "Cmedit.DocModel"
--   whatever the parts declare.
--
-- The map between reflow paragraphs and canonical ordinals that the editor
-- keeps for Alt+T is not returned here: it belongs to the /reflow/ mapping
-- (@Cmedit.Docx.docxParsIndexed@, also A's), which reads one member and
-- must stay cheap.
--
-- __How it works.__ The small parts (styles, theme, numbering, settings,
-- font table, notes, headers) are read first; the body is then
-- /streamed/ ('nsEvents'), one paragraph tree at a time, while tables,
-- content controls, custom XML and body-level alternate content are walked
-- as events, so neither a huge body nor a body wrapped in one content
-- control is ever a single tree. Each paragraph is first read into a raw
-- form whose properties are still partial ("Cmedit.DocxStyle"), then
-- resolved through the cascade; a table cell's paragraphs are resolved
-- when their row closes, once the table style's conditional formatting
-- for the cell (which needs to know whether the row is the last) is
-- known. List labels, field state, footnote ids and the canonical ordinal
-- are decided as the stream passes, in document order.
parseDocx :: Package -> DocModel
parseDocx pkg =
  let dm = parsePackage pkg
  in forceDocModel dm `seq` dm

-- | The main document part of a package, by the shared resolver of plan
-- §4.3: the package relationships, then the content types, then the path
-- heuristic of @Cmedit.Docx.docxBodyMember@.
docxBodyPart :: Package -> Maybe Text
docxBodyPart pkg = docxBodyResolve (pkgMembers pkg) (readRoot "_rels/.rels") (readRoot "[Content_Types].xml")
  where
    -- The two root parts by exact name first (no index of every member).
    readRoot n = case pkgRead pkg n of
      Just b -> Just b
      Nothing -> lookupMember (memberIndex (pkgMembers pkg)) n >>= pkgRead pkg

------------------------------------------------------------------------------
-- The parse environment

-- What does not change while a package is parsed.
data Env = Env
  { evPkg      :: Package
  , evIdx      :: MemberIndex
  , evTheme    :: ThemeInfo
  , evSet      :: SettingsInfo
  , evStyles   :: Styles
  , evNum      :: Numbering
  , evCore     :: CoreProps
  , evMathFont :: Text
  , evDefRun   :: RunProps
  , evRels     :: Text -> ([Rel], RelLookup)
      -- ^ A part's relationships (memoised lazily per part).
  , evTree     :: Text -> Maybe (Element, RelLookup)
      -- ^ A part parsed whole with its relationships. __Not memoised__: a
      -- tree costs many times its XML, so it is built for the one consumer
      -- that asked and released with it (Fable review #3, S7); what is
      -- built /from/ an object part is memoised instead ('evChart',
      -- 'psSmart').
  , evChart    :: Text -> ChartRes
      -- ^ A chart part's object, parsed once however many references it
      -- has (memoised lazily per member; review #3, B1).
  , evDspShapes :: Text -> Int
      -- ^ The shapes of a SmartArt cached-drawing part (memoised lazily).
  , evDataExt  :: Text -> Maybe Text
      -- ^ A SmartArt data part's @dsp:dataModelExt\/\@relId@ (memoised lazily).
  , evBody     :: Text
  }

th0 :: Env -> Theme
th0 = tiTheme . evTheme

-- Which kind of story is being read.
data Story = StBody | StHdr | StNote | StBox
  deriving (Eq, Show)

data Ctx = Ctx
  { cxStory    :: !Story
  , cxPart     :: !Text
  , cxRels     :: RelLookup
  , cxRelList  :: [Rel]
  , cxTbl      :: !Int            -- ^ Tables around the current position.
  , cxShape    :: !Int            -- ^ Text boxes around the current position.
  , cxFallback :: !Bool           -- ^ Inside a selected body-level @mc:Fallback@: ordinals repeat.
  , cxAuto     :: !(Maybe Color)  -- ^ A text box's replacement for the automatic text colour.
  }

------------------------------------------------------------------------------
-- Raw (partially resolved) content

-- | A run's direct properties ('rStyle' included): the key a run's
-- resolution is memoised on.
type RunKey = RPr

data RawItem
  = XText !Text
  | XTab
  | XPTab !PTab
  | XBreak !BreakKind
  | XField !DynField !(Maybe NumFmt) !Text
  | XObj !Twip64 !Twip64 !Object
  | XFoot !Int !(Maybe Text)
  | XEndn !Int !(Maybe Text)
  | XMark
  | XAnchor !Int
  | XMath !Element

data RawInl = RawInl !RunKey !RawItem

data RawPar = RawPar
  { rpOrd    :: !Int
  , rpStyleId :: !Text
  , rpDirect :: !PPr
  , rpMarkR  :: !RPr
  , rpLabel  :: !(Maybe LabelInfo)
  , rpInl    :: ![RawInl]          -- ^ In order.
  , rpFloats :: ![FloatObj]        -- ^ In order.
  , rpSect   :: !(Maybe Element)
  }

data RawBlock = RBPar !RawPar | RBTable !Table

-- How a table cell's conditional formatting enters the cascade.
data CondCtx = CondCtx
  { ccKey :: !(Text, Int)   -- ^ Table style and applied conditions ("" and -1: not in a table).
  , ccP   :: !PPr
  , ccR   :: !RPr
  }

noCond :: CondCtx
noCond = CondCtx (T.empty, -1) emptyPPr emptyRPr

-- One open complex field.
data Phase = InCode | InResult
  deriving (Eq)

data FieldKind = FkDyn !DynField !(Maybe NumFmt) | FkTitle | FkAuthor | FkPlain
  deriving (Eq)

data Frame = Frame
  { frPhase :: !Phase
  , frCode  :: ![Text]           -- ^ Instruction text, reversed.
  , frKind  :: !(Maybe FieldKind)
  , frCap   :: ![Text]           -- ^ Captured result text, reversed.
  , frKey   :: !RunKey           -- ^ Run properties for the field's own inline.
  , frKeyed :: !Bool             -- ^ 'frKey' came from a result run.
  }

------------------------------------------------------------------------------
-- State

data PS = PS
  { psEv       :: [NsEvent]
  , psOrd      :: !Int            -- ^ The next canonical ordinal.
  , psBlocks   :: !Int
  , psStop     :: !Bool
  , psNoteSet  :: !(S.Set String)
  , psNoteRev  :: ![String]
  , psNum      :: !NumState
  , psFields   :: ![Frame]
  , psFieldSkip :: !Int
  , psInl      :: ![RawInl]       -- ^ The paragraph being read, reversed.
  , psFl       :: ![FloatObj]     -- ^ Its floats, reversed.
  , psFlN      :: !Int
  , psMemoR    :: !(M.Map ((Text, Int), Text, RPr) RunProps)
  , psMergedR  :: !(M.Map RPr RunProps)
  , psShowR    :: !(M.Map String RunProps)
  , psFonts    :: !(M.Map (Text, Text, Text, Text, Int) RunFonts)
  , psMemoP    :: !(M.Map ((Text, Int), Text, Maybe PPr, PPr) ParProps)
  , psShowP    :: !(M.Map String ParProps)
  , psStyleIds :: !(M.Map Text Int)
  , psFootIds  :: !IS.IntSet
  , psEndIds   :: !IS.IntSet
  , psHasEnd   :: !Bool
  , psBody     :: !(Seq Block)
  , psSecStart :: !Int
  , psSecs     :: !(Seq (Int, Int, Element))  -- ^ Closed sections: start, count, their @w:sectPr@.
  , psFinalSect :: !(Maybe Element)
  , psBg       :: !(Maybe Element)
  , psBudgetOn :: !Bool           -- ^ This state charges the object budget (off in a text box's sub-parse, whose content its drawing was charged for).
  , psPoints   :: !Int            -- ^ Chart points the document may still add ('maxDocChartPoints').
  , psShapes   :: !Int            -- ^ Shapes it may still add ('maxDocShapes').
  , psChartBytes :: !Int          -- ^ Chart XML it may still parse ('maxDocChartXmlBytes').
  , psChartSeen :: !(S.Set Text)  -- ^ Chart parts already charged for their XML.
  , psSmart    :: !(M.Map (Text, Text, Twip64, Twip64) (Object, [String]))
      -- ^ SmartArt objects by (referring part, data part, extent): parsed once per placement size.
  }

type P = State PS

initPS :: [NsEvent] -> PS
initPS evs = PS
  { psEv = evs, psOrd = 0, psBlocks = 0, psStop = False
  , psNoteSet = S.empty, psNoteRev = [], psNum = emptyNumState
  , psFields = [], psFieldSkip = 0, psInl = [], psFl = [], psFlN = 0
  , psMemoR = M.empty, psMergedR = M.empty, psShowR = M.empty, psFonts = M.empty
  , psMemoP = M.empty, psShowP = M.empty, psStyleIds = M.empty
  , psFootIds = IS.empty, psEndIds = IS.empty, psHasEnd = False
  , psBody = Seq.empty, psSecStart = 0, psSecs = Seq.empty, psFinalSect = Nothing, psBg = Nothing
  , psBudgetOn = True, psPoints = maxDocChartPoints, psShapes = maxDocShapes
  , psChartBytes = maxDocChartXmlBytes, psChartSeen = S.empty, psSmart = M.empty }

note :: String -> P ()
note n = modify' $ \s ->
  if S.member n (psNoteSet s) || S.size (psNoteSet s) >= 64 then s
  else s { psNoteSet = S.insert n (psNoteSet s), psNoteRev = n : psNoteRev s }

notes :: [String] -> P ()
notes = mapM_ note

peekEv :: P (Maybe NsEvent)
peekEv = gets $ \s -> case psEv s of
  (e : _) -> Just e
  [] -> Nothing

dropEv :: P ()
dropEv = modify' $ \s -> s { psEv = drop 1 (psEv s) }

dropElem :: P ()
dropElem = modify' $ \s -> s { psEv = skipElement (psEv s) }

-- Take the element at the head of the stream as a tree.
takeTree :: Int -> P (Maybe Element)
takeTree budget = do
  evs <- gets psEv
  case takeElement defaultSupportedNs budget evs of
    Just (el, cut, rest) -> do
      modify' $ \s -> s { psEv = rest }
      when cut (note "part of the document was too large to read and was cut")
      pure (Just el)
    Nothing -> pure Nothing

-- Nodes one paragraph or property tree may hold.
parBudget :: Int
parBudget = 200000

-- Run a child loop: the element's start has been consumed; handle each
-- child start (the handler must consume the whole child), and consume the
-- element's end.
childLoop :: (acc -> NsEvent -> P acc) -> acc -> P acc
childLoop h = go
  where
    go !acc = do
      m <- peekEv
      case m of
        Nothing -> pure acc
        Just NsEnd -> dropEv >> pure acc
        Just (NsText _) -> dropEv >> go acc
        Just st -> h acc st >>= go

------------------------------------------------------------------------------
-- The canonical ordinal while streaming

-- The canonical @w:p@ count of the element at the head of a stream (its
-- own @w:p@ included), by the rules of 'canonicalParCount'.
canonCount :: [NsEvent] -> Int
canonCount evs = case evs of
  (NsStart q _ _ : rest)
    | canonicalSkipped q -> 0
    | otherwise -> go (1 :: Int) 0 (if q == pQ then 1 else 0) rest
  _ -> 0
  where
    pQ = QName NsW "p"
    -- depth inside the element, depth at which a skipped subtree began, count
    go !d !skip !n es = case es of
      [] -> n
      (e : r) -> case e of
        NsText _ -> go d skip n r
        NsStart q' _ _
          | skip > 0 -> go (d + 1) skip n r
          | canonicalSkipped q' -> go (d + 1) (d + 1) n r
          | q' == pQ -> go (d + 1) skip (n + 1) r
          | otherwise -> go (d + 1) skip n r
        NsEnd
          | d == 1 -> n
          | skip > 0 && d == skip -> go (d - 1) 0 n r
          | otherwise -> go (d - 1) skip n r

-- Issue the ordinals of the element at the head of the stream; the first.
issueOrd :: Ctx -> P Int
issueOrd cx
  | cxStory cx /= StBody = pure (-1)
  | cxFallback cx = gets (\s -> max 0 (psOrd s - 1))
  | otherwise = do
      s <- get
      let n = canonCount (psEv s)
          o = psOrd s
      put s { psOrd = o + n }
      pure (if n > 0 then o else max 0 (o - 1))

-- Drop an element, still issuing the ordinals of the paragraphs inside it.
skipCounting :: Ctx -> P ()
skipCounting cx = do
  when (cxStory cx == StBody && not (cxFallback cx)) $ modify' $ \s ->
    s { psOrd = psOrd s + canonCount (psEv s) }
  dropElem

-- The last ordinal issued (what a synthesised paragraph repeats).
lastOrd :: Ctx -> P Int
lastOrd cx
  | cxStory cx /= StBody = pure (-1)
  | otherwise = gets (\s -> max 0 (psOrd s - 1))

------------------------------------------------------------------------------
-- Alternate content met as events

-- The index among an alternate content's element children of the branch
-- 'selectAlternate' would pick, and whether it is the fallback. The
-- stream begins just inside the alternate content.
acSelect :: [NsEvent] -> Maybe (Int, Bool)
acSelect = go (0 :: Int) Nothing
  where
    go !i fb evs = case evs of
      (NsStart q as sc : _)
        | q == QName NsMc "Choice", ok as sc -> Just (i, False)
        | q == QName NsMc "Fallback", fb == Nothing -> go (i + 1) (Just i) (skipElement evs)
        | otherwise -> go (i + 1) fb (skipElement evs)
      (NsText _ : r) -> go i fb r
      _ -> fmap (\j -> (j, True)) fb
    ok as sc = case lookup (QName NsNone "Requires") as of
      Nothing -> False
      Just req -> let ps = T.words req
                  in not (null ps) && all (defaultSupportedNs . resolvePrefix sc) ps

-- Walk a body-, row- or cell-level alternate content: the selected branch
-- through @inner@ (a fallback with repeated ordinals), the paragraphs of
-- every other choice counted, everything else dropped.
alternate :: Ctx -> (Ctx -> acc -> P acc) -> acc -> P acc
alternate cx inner acc0 = do
  dropEv
  sel <- gets (acSelect . psEv)
  let go !i !acc = do
        m <- peekEv
        case m of
          Nothing -> pure acc
          Just NsEnd -> dropEv >> pure acc
          Just (NsText _) -> dropEv >> go i acc
          Just (NsStart q _ _)
            | Just (j, fb) <- sel, j == i -> do
                dropEv
                acc' <- inner (if fb then cx { cxFallback = True } else cx) acc
                go (i + 1) acc'
            | q == QName NsMc "Fallback" -> dropElem >> go (i + 1) acc
            | otherwise -> skipCounting cx >> go (i + 1) acc
  go (0 :: Int) acc0

------------------------------------------------------------------------------
-- Blocks

type Emit acc = acc -> RawBlock -> P acc

countBlock :: P Bool
countBlock = do
  s <- get
  if psBlocks s >= maxDocBlocks
    then do
      unless (psStop s) $ do
        put s { psStop = True }
        note "the document has too many paragraphs and tables; the rest is not shown"
      pure False
    else put s { psBlocks = psBlocks s + 1 } >> pure True

blockH :: Env -> Ctx -> Emit acc -> acc -> NsEvent -> P acc
blockH env cx emit acc ev = case ev of
  NsStart q _ _ -> do
    stop <- gets psStop
    if | stop && q == QName NsW "sectPr" && cxStory cx == StBody && cxTbl cx == 0 -> finalSect
       | stop -> skipCounting cx >> pure acc
       | q == QName NsW "p" -> do
           mp <- paragraph env cx
           case mp of
             Just rp -> emit acc (RBPar rp)
             Nothing -> pure acc
       | q == QName NsW "tbl" ->
           if cxTbl cx >= maxTableNestDepth
             then do
               note "tables nested too deeply are shown as their paragraphs"
               dropEv
               childLoop (blockH env cx emit) acc
             else do
               mt <- table env cx
               case mt of
                 Just t -> emit acc (RBTable t)
                 Nothing -> pure acc
       | q == QName NsMc "AlternateContent" ->
           alternate cx (\cx' a -> childLoop (blockH env cx' emit) a) acc
       | q == QName NsW "sectPr" && cxStory cx == StBody && cxTbl cx == 0 -> finalSect
       | canonicalSkipped q -> dropElem >> pure acc
       | q == QName NsW "altChunk" -> do
           note "embedded alternative-format content (altChunk) is not shown"
           dropElem >> pure acc
       | otherwise -> dropEv >> childLoop (blockH env cx emit) acc
  _ -> dropEv >> pure acc
  where
    finalSect = do
      me <- takeTree parBudget
      modify' $ \s -> s { psFinalSect = me }
      pure acc

-- A story's blocks, resolved (headers, footers, notes, text boxes).
storyBlocks :: Env -> Ctx -> P (Seq Block)
storyBlocks env cx = do
  raws <- childLoop (blockH env cx (\a b -> pure (a Seq.|> b))) Seq.empty
  traverse (resolveBlock env noCond (cxAuto cx)) raws

resolveBlock :: Env -> CondCtx -> Maybe Color -> RawBlock -> P Block
resolveBlock env cc auto rb = case rb of
  RBPar rp -> BPar <$> resolvePar env cc auto rp
  RBTable t -> pure (BTable t)   -- a table's cells were resolved (with the colour) when its rows closed

------------------------------------------------------------------------------
-- Paragraphs

paragraph :: Env -> Ctx -> P (Maybe RawPar)
paragraph env cx = do
  ok <- countBlock
  if not ok then skipCounting cx >> pure Nothing else do
    o <- issueOrd cx
    me <- takeTree parBudget
    case me of
      Nothing -> pure Nothing
      Just el -> Just <$> readPar env cx o el

-- The paragraph style a paragraph uses: its own if it names a paragraph
-- style that exists, else the default paragraph style.
parStyleId :: Styles -> PPr -> Text
parStyleId st d = case pStyleId d of
  Just s | Just sd <- styleOf st s, sdType sd == "paragraph" -> s
  _ -> fromMaybe T.empty (stDefaultPar st)

readPar :: Env -> Ctx -> Int -> Element -> P RawPar
readPar env cx o el = do
  let th = th0 env
      st = evStyles env
      pPr = child NsW "pPr" el
      direct = maybe emptyPPr (readPPr th) pPr
      markR = maybe emptyRPr (readRPr th) (pPr >>= child NsW "rPr")
      sid = parStyleId st direct
      styP = esP (effStyle st sid)
      sect = if cxStory cx == StBody && cxTbl cx == 0 then pPr >>= child NsW "sectPr" else Nothing
  when (pFrame direct) (note "text frames are laid out in the flow")
  when (pLinesSpacing direct) (note "spacing and indents in character or line units are not applied")
  when (pMirror direct) (note "mirrored indents are not applied")
  when (fromMaybe False (pBidi (styP <> direct))) (note "RTL/complex-script shaping not supported")
  when (cxStory cx == StBody && cxTbl cx > 0 && isJust (pPr >>= child NsW "sectPr"))
    (note "a section break inside a table is ignored")
  -- Numbering, in document order.
  let numId = pNumId direct `orM` pNumId styP
      ilvl = case pIlvl direct `orM` pIlvl styP of
        Just l -> l
        Nothing -> fromMaybe 0 (numId >>= \n -> levelForStyle st (evNum env) n sid)
  label <- case numId of
    Just n | n > 0 -> do
      ns <- gets psNum
      let (ml, ns') = numLabel st (evNum env) ns n ilvl
      modify' $ \s -> s { psNum = ns' }
      mapM_ (notes . liNotes) ml
      pure ml
    _ -> pure Nothing
  modify' $ \s -> s { psInl = [], psFl = [], psFlN = 0 }
  walkKids env cx sid (childElems el)
  s <- get
  put s { psInl = [], psFl = [], psFlN = 0 }
  pure RawPar
    { rpOrd = o, rpStyleId = sid, rpDirect = direct, rpMarkR = markR
    , rpLabel = label, rpInl = reverse (psInl s), rpFloats = reverse (psFl s), rpSect = sect }
  where
    orM (Just a) _ = Just a
    orM Nothing b = b

-- Elements under a paragraph (or a run container inside one).
walkKids :: Env -> Ctx -> Text -> [Element] -> P ()
walkKids env cx sid = mapM_ kid
  where
    kid e = case elName e of
      QName NsW l -> case l of
        "pPr" -> pure ()
        "r" -> runEl env cx sid e
        "fldSimple" -> fldSimple env cx sid e
        "del" -> pure ()
        "moveFrom" -> pure ()
        "sdtPr" -> pure ()
        "sdtEndPr" -> pure ()
        "bookmarkStart" -> pure ()
        "bookmarkEnd" -> pure ()
        "proofErr" -> pure ()
        "commentRangeStart" -> pure ()
        "commentRangeEnd" -> pure ()
        "permStart" -> pure ()
        "permEnd" -> pure ()
        "rPrChange" -> pure ()
        "pPrChange" -> pure ()
        "subDoc" -> note "subdocuments are not shown"
        _ -> walkKids env cx sid (childElems e)
      QName NsM "oMathPara" -> emitItem emptyRPr (XMath e)
      QName NsM "oMath" -> emitItem emptyRPr (XMath e)
      QName NsMc _ -> walkKids env cx sid (childElems e)
      _ -> walkKids env cx sid (childElems e)

-- Is a run hidden (@w:vanish@ anywhere in its cascade, the table style
-- aside)?
runHidden :: Env -> Text -> RPr -> Bool
runHidden env sid d =
  let st = evStyles env
      cs = charStyleId st (rStyle d)
      v = rVanish d `orElse` rVanish (esR (effStyle st cs)) `orElse` rVanish (esR (effStyle st sid))
          `orElse` rVanish (stDefRPr st)
  in fromMaybe False v
  where
    orElse (Just a) _ = Just a
    orElse Nothing b = b

charStyleId :: Styles -> Maybe Text -> Text
charStyleId st m = case m of
  Just s | Just sd <- styleOf st s, sdType sd == "character" -> s
  _ -> fromMaybe T.empty (stDefaultChar st)

runEl :: Env -> Ctx -> Text -> Element -> P ()
runEl env cx sid r = do
  when (rRtl rk == Just True) (note "RTL/complex-script shaping not supported")
  go False (childElems r)
  where
    th = th0 env
    rk = maybe emptyRPr (readRPr th) (child NsW "rPr" r)
    hidden = runHidden env sid rk
    vis act = unless hidden act
    go _ [] = pure ()
    go cm (e : es) = case elName e of
      QName NsW l -> case l of
        "rPr" -> go cm es
        "t" -> vis (emitText rk (textOf e)) >> go cm es
        "tab" -> vis (emitItem rk XTab) >> go cm es
        "ptab" -> vis (emitItem rk (XPTab (ptabOf e))) >> go cm es
        "br" -> vis (emitItem rk (XBreak (brOf e))) >> go cm es
        "cr" -> vis (emitItem rk (XBreak (BrLine ClearNone))) >> go cm es
        "noBreakHyphen" -> vis (emitText rk "\x2011") >> go cm es
        "softHyphen" -> vis (emitText rk "\x00AD") >> go cm es
        "sym" -> vis (symEl e) >> go cm es
        "fldChar" -> fldChar env rk e >> go cm es
        "instrText" -> instr (textOf e) >> go cm es
        "footnoteReference" -> do
          let (mark, rest) = customMark e es
          vis (noteRef True e mark)
          go cm rest
        "endnoteReference" -> do
          let (mark, rest) = customMark e es
          vis (noteRef False e mark)
          go cm rest
        "footnoteRef" -> vis (when (cxStory cx == StNote) (emitItem rk XMark)) >> go cm es
        "endnoteRef" -> vis (when (cxStory cx == StNote) (emitItem rk XMark)) >> go cm es
        "pgNum" -> vis (emitItem rk (XField FldPage Nothing T.empty)) >> go cm es
        "drawing" -> vis (drawingEl env cx rk e) >> go cm es
        "pict" -> vis (vmlEl env cx rk e) >> go cm es
        "object" -> vis (vmlEl env cx rk e) >> go cm es
        "ruby" -> do
          note "ruby annotations are shown as their base text"
          case child NsW "rubyBase" e of
            Just b -> walkKids env cx sid (childElems b)
            Nothing -> pure ()
          go cm es
        _ -> go cm es
      QName NsM "oMath" -> vis (emitItem rk (XMath e)) >> go cm es
      _ -> go cm es
    -- A custom reference mark is the text of the run's following w:t
    -- elements.
    customMark e es
      | maybe False (readOnOff . Just) (ownAttr "customMarkFollows" e) =
          let (ts, rest) = span (\x -> elIs NsW "t" x) es
          in (Just (T.copy (T.concat (map textOf ts))), rest)
      | otherwise = (Nothing, es)
    noteRef isFoot e mark
      | cxStory cx /= StBody = pure ()
      | otherwise = case attr NsW "id" e >>= readInt of
          Nothing -> pure ()
          Just i -> do
            s <- get
            let known = IS.member i (if isFoot then psFootIds s else psEndIds s)
            when known $
              if isFoot then emitItem rk (XFoot i mark)
              else do
                modify' $ \s' -> s' { psHasEnd = True }
                emitItem rk (XEndn i mark)
    symEl e = case (ownAttr "font" e, ownAttr "char" e >>= hexChar) of
      (mf, Just c) ->
        let font = fmap (FrName . T.copy . T.strip) mf
            rk' = case font of
              Just f -> rk { rAscii = Just f, rHAnsi = Just f }
              Nothing -> rk
        in emitText rk' (T.singleton c)
      _ -> pure ()
    hexChar t =
      let h = T.strip t
      in if T.null h || T.length h > 6 || not (T.all isHexDigit h) then Nothing
         else let v = T.foldl' (\a ch -> a * 16 + digitToInt ch) 0 h
              in if v < 0x20 || v > 0x10FFFF || (v >= 0xD800 && v <= 0xDFFF) then Nothing else Just (chr v)

ptabOf :: Element -> PTab
ptabOf e =
  PTab (case ownAttr "alignment" e of
          Just "center" -> AlCenter
          Just "right" -> AlRight
          _ -> AlLeft)
       (case ownAttr "relativeTo" e of
          Just "indent" -> PTabIndent
          _ -> PTabMargin)
       (case ownAttr "leader" e of
          Just "dot" -> LeaderDot
          Just "hyphen" -> LeaderHyphen
          Just "underscore" -> LeaderUnderscore
          Just "middleDot" -> LeaderMiddleDot
          _ -> LeaderNone)

brOf :: Element -> BreakKind
brOf e = case ownAttr "type" e of
  Just "page" -> BrPage
  Just "column" -> BrColumn
  _ -> BrLine (case ownAttr "clear" e of
                 Just "left" -> ClearLeft
                 Just "right" -> ClearRight
                 Just "all" -> ClearAll
                 _ -> ClearNone)

-- Text of a w:t: tabs become tab inlines, a line separator a line break,
-- other control characters are dropped.
emitText :: RunKey -> Text -> P ()
emitText rk t
  | T.null t = pure ()
  | T.all (\c -> c >= ' ' && c /= '\x2028' && c /= '\x2029' && c /= '\x7f') t = emitItem rk (XText t)
  | otherwise = mapM_ piece (T.groupBy (\a b -> plain a && plain b) t)
  where
    plain c = c >= ' ' && c /= '\x2028' && c /= '\x2029' && c /= '\x7f'
    piece p = case T.uncons p of
      Just (c, _) | plain c -> emitItem rk (XText p)
                  | c == '\t' -> emitItem rk XTab
                  | c == '\x2028' || c == '\x2029' -> emitItem rk (XBreak (BrLine ClearNone))
                  | otherwise -> pure ()
      Nothing -> pure ()

-- Where an item goes, given the open fields: nowhere inside a field's
-- instruction, into the capture of the innermost field whose result the
-- model replaces (PAGE, TITLE, …), or into the paragraph.
emitItem :: RunKey -> RawItem -> P ()
emitItem rk item = do
  s <- get
  let frames = psFields s
  if any ((== InCode) . frPhase) frames then pure ()
  else case break capturing frames of
    (inner, f : outer) -> case item of
      XText t -> put s { psFields = inner ++ f { frCap = t : frCap f
                                               , frKey = if frKeyed f then frKey f else rk
                                               , frKeyed = True } : outer }
      _ -> pure ()
    (_, []) -> case item of
      XText t -> put s { psInl = RawInl rk (XText (T.copy t)) : psInl s }
      _ -> put s { psInl = RawInl rk item : psInl s }
  where
    capturing f = case frKind f of
      Just (FkDyn _ _) -> True
      Just FkTitle -> True
      Just FkAuthor -> True
      _ -> False

-- A float and its anchor, unless the text is not being shown.
emitFloat :: Ctx -> RunKey -> FloatObj -> P ()
emitFloat cx rk fo
  | cxStory cx == StBox = note "floating objects inside text boxes are not shown"
  | otherwise = do
      s <- get
      let frames = psFields s
          shown = not (any ((== InCode) . frPhase) frames) && not (any capturing frames)
      when shown $ do
        let i = psFlN s
        put s { psFl = fo : psFl s, psFlN = i + 1, psInl = RawInl rk (XAnchor i) : psInl s }
  where
    capturing f = case frKind f of
      Just FkPlain -> False
      Nothing -> False
      _ -> True

------------------------------------------------------------------------------
-- Fields

fldChar :: Env -> RunKey -> Element -> P ()
fldChar env rk e = case ownAttr "fldCharType" e of
  Just "begin" -> do
    s <- get
    if psFieldSkip s > 0 || length (psFields s) >= maxFieldNestDepth
      then do
        put s { psFieldSkip = psFieldSkip s + 1 }
        note "fields nested too deeply are not read"
      else put s { psFields = Frame InCode [] Nothing [] rk False : psFields s }
  Just "separate" -> do
    s <- get
    if psFieldSkip s > 0 then pure () else case psFields s of
      (f : up) | frPhase f == InCode -> do
        let k = fieldKind (T.concat (reverse (frCode f)))
        put s { psFields = f { frPhase = InResult, frKind = Just k } : up }
        noteField (T.concat (reverse (frCode f)))
      _ -> pure ()
  Just "end" -> do
    s <- get
    if psFieldSkip s > 0 then put s { psFieldSkip = psFieldSkip s - 1 }
    else case psFields s of
      (f : up) -> do
        put s { psFields = up }
        let code = T.concat (reverse (frCode f))
            k = fromMaybe (fieldKind code) (frKind f)
        when (frPhase f == InCode) (noteField code)
        finishField env k f
      [] -> pure ()
  _ -> pure ()

instr :: Text -> P ()
instr t = modify' $ \s -> case psFields s of
  (f : up) | psFieldSkip s == 0, frPhase f == InCode, length (frCode f) < 256 ->
    s { psFields = f { frCode = T.copy (T.take 4096 t) : frCode f } : up }
  _ -> s

noteField :: Text -> P ()
noteField code = case T.words (T.toUpper code) of
  ("STYLEREF" : _) -> note "STYLEREF fields show their saved result"
  _ -> pure ()

fieldKind :: Text -> FieldKind
fieldKind code = case T.words code of
  (w : rest) -> case T.toUpper w of
    "PAGE" -> FkDyn FldPage (fmtSwitch rest)
    "NUMPAGES" -> FkDyn FldNumPages (fmtSwitch rest)
    "SECTIONPAGES" -> FkDyn FldSectionPages (fmtSwitch rest)
    "TITLE" -> FkTitle
    "AUTHOR" -> FkAuthor
    _ -> FkPlain
  [] -> FkPlain
  where
    fmtSwitch ws = case dropWhile (/= "\\*") ws of
      (_ : f : _) -> case T.unpack f of
        "roman" -> Just NfLowerRoman
        "ROMAN" -> Just NfUpperRoman
        "Roman" -> Just NfUpperRoman
        "alphabetic" -> Just NfLowerLetter
        "ALPHABETIC" -> Just NfUpperLetter
        "Alphabetic" -> Just NfUpperLetter
        "Arabic" -> Just NfDecimal
        "arabic" -> Just NfDecimal
        _ -> Nothing
      _ -> Nothing

finishField :: Env -> FieldKind -> Frame -> P ()
finishField env k f = do
  let cached = T.copy (T.concat (reverse (frCap f)))
      core = evCore env
      pick t = if T.null t then cached else t
  case k of
    FkDyn d fmt -> emitItem (frKey f) (XField d fmt cached)
    FkTitle -> emitText (frKey f) (pick (cpTitle core))
    FkAuthor -> emitText (frKey f) (pick (cpAuthor core))
    FkPlain -> pure ()

-- @w:fldSimple@: the instruction is an attribute and the children are the
-- result.
fldSimple :: Env -> Ctx -> Text -> Element -> P ()
fldSimple env cx sid e = do
  let code = fromMaybe T.empty (ownAttr "instr" e)
      k = fieldKind code
      rk = case [ r | r <- childElems e, elIs NsW "r" r ] of
        (r : _) -> maybe emptyRPr (readRPr (th0 env)) (child NsW "rPr" r)
        [] -> emptyRPr
  noteField code
  depth <- gets (length . psFields)
  if depth >= maxFieldNestDepth then walkKids env cx sid (childElems e) else do
    modify' $ \s -> s { psFields = Frame InResult [] (Just k) [] rk False : psFields s }
    walkKids env cx sid (childElems e)
    s <- get
    case psFields s of
      (f : up) -> put s { psFields = up } >> finishField env k f
      [] -> pure ()

------------------------------------------------------------------------------
-- Objects

drawEnv :: Env -> Ctx -> DrawParseEnv
drawEnv env cx = DrawParseEnv
  { dpRels = cxRels cx
  , dpRelsOfKind = relsOfKind (evIdx env) (cxPart cx) (cxRelList cx)
  , dpPart = evTree env
  , dpTextBox = \col el -> textBox env cx col el
  , dpObject = \rels el -> if elIs NsC "chart" el then Just (fst (chartRef env rels el)) else Nothing
  , dpTheme = th0 env
  , dpThemeXml = tiRoot (evTheme env)
  , dpBase = evDefRun env }

-- The blocks of a text box (@w:txbxContent@), parsed apart from the
-- document's state: paragraphs carry ordinal -1, note references and floats
-- are dropped, and the nesting is cut at 'maxShapeNestDepth'.
textBox :: Env -> Ctx -> Maybe Color -> Element -> Seq Block
textBox env cx col el
  | cxShape cx >= maxShapeNestDepth = Seq.empty
  | otherwise =
      let cx' = cx { cxStory = StBox, cxTbl = 0, cxShape = cxShape cx + 1, cxFallback = False, cxAuto = col }
          evs = concatMap nodeEvents (elKids el) ++ [NsEnd]
      in evalState (storyBlocks env cx') ((initPS evs) { psBudgetOn = False })

nodeEvents :: Node -> [NsEvent]
nodeEvents n = case n of
  NText t -> [NsText t]
  NElem e -> NsStart (elName e) (elAttrs e) (elScope e) : concatMap nodeEvents (elKids e) ++ [NsEnd]

chartRef :: Env -> RelLookup -> Element -> (Object, [String])
chartRef env rels el = case chartPartOf rels el of
  Left why -> (ObjPlaceholder "Chart", [why])
  Right p -> let r = evChart env p in (crObj r, crNotes r)

-- The part a @c:chart@ reference names, or why there is none.
chartPartOf :: RelLookup -> Element -> Either String Text
chartPartOf rels el = case attr NsR "id" el of
  Nothing -> Left "a chart with no part is not shown"
  Just rid -> case rels rid of
    RelPart p _ -> Right p
    RelExternal _ -> Left "linked (external) charts are not shown"
    RelMissing -> Left "a chart part is missing"

-- | A chart part's parsed object, its notes and its points (what the
-- object budget charges each reference).
data ChartRes = ChartRes
  { crObj    :: !Object
  , crNotes  :: ![String]
  , crPoints :: !Int
  }

chartPart :: Env -> Text -> ChartRes
chartPart env p = case pkgRead (evPkg env) p >>= parseTree of
  Nothing -> ChartRes (ObjPlaceholder "Chart") ["a chart part could not be read"] 0
  Just (root, cut) ->
    let crels = snd (evRels env p)
        cutN = [ "a chart part was too large and was cut" | cut ]
    in case parseChart (ChartParseEnv (th0 env) (evDefRun env) crels) root of
         (Just ir, ns) -> ChartRes (ObjChart ir) (ns ++ cutN) (chartPoints ir)
         (Nothing, ns) -> ChartRes (ObjPlaceholder "Chart") (ns ++ cutN ++ ["some charts are not shown"]) 0

chartPoints :: ChartIR -> Int
chartPoints ir = sum [ 1 + length (serVals s) + length (serSizes s) + catLen (serCats s)
                     | pl <- chPlots ir, s <- plSeries pl ]
  where
    catLen c = case c of
      CatsNone -> 0
      CatsText ts -> length ts
      CatsNum xs -> length xs

------------------------------------------------------------------------------
-- The object budget (Fable review #3, B1)

-- | What one document's objects may add up to, counted per /reference/
-- (a chart drawn twice costs twice: every copy is forced and painted):
-- chart points (values, sizes and categories of every series), shapes (of
-- drawings, groups, SmartArt and VML), and the chart XML parsed (each
-- distinct part once). Past any of them an object becomes a placeholder and
-- the document says so. An ordinary document is orders of magnitude below
-- each: a report's charts hold hundreds of points, its drawings dozens of
-- shapes.
maxDocChartPoints, maxDocShapes, maxDocChartXmlBytes, maxObjectPartBytes :: Int
maxDocChartPoints = 1000000
maxDocShapes = 200000
maxDocChartXmlBytes = 16 * 1024 * 1024

-- | One chart or SmartArt cached-drawing part larger than this is a
-- placeholder without being parsed. Equal to @Cmedit.Zip.maxMemberBytes@:
-- the largest single part a driver reads, so any one chart a document has
-- is drawn (a 40-series, 10 000-point chart is 14 MB of XML and parses in
-- about 1.5 s), while 'maxDocChartXmlBytes' bounds what all of them cost
-- together.
maxObjectPartBytes = 16 * 1024 * 1024

-- Charge an object element (the child of an @a:graphicData@, a @w:pict@)
-- for everything it will build, before building it: the chart parts it
-- references (anywhere inside, text boxes and groups included), the
-- SmartArt drawings it hops to, and the shapes it holds. 'False' (and a
-- note) when it does not fit; then nothing is charged and the caller shows
-- a placeholder.
chargeObject :: Env -> Ctx -> Element -> P Bool
chargeObject env cx el = do
  s <- get
  if not (psBudgetOn s) then pure True else do
    let descs = selfAndDescendants el
        charts = [ p | d <- descs, elIs NsC "chart" d, Right p <- [chartPartOf (cxRels cx) d] ]
        smart = [ evDspShapes env dp | d <- descs, elIs NsDgm "relIds" d, Just dp <- [smartArtPart env cx d] ]
        shapes = length [ () | d <- descs, shapeLike d ] + sum smart
        newParts = nubOrd [ p | p <- charts, not (S.member p (psChartSeen s)) ]
        partBytes p = maybe 0 BS.length (pkgRead (evPkg env) p)
        newBytes = sum (map partBytes newParts)
        hugePart = any ((> maxObjectPartBytes) . partBytes) newParts
                   || any (maybe False ((> maxObjectPartBytes) . partBytes) . smartArtPart env cx)
                          [ d | d <- descs, elIs NsDgm "relIds" d ]
    if hugePart
      then note "charts and SmartArt too large to read are shown as placeholders" >> pure False
      else if newBytes > psChartBytes s
      then over "chart parts" >> pure False
      else do
        let points = sum [ crPoints (evChart env p) | p <- charts ]
        if points > psPoints s || shapes > psShapes s
          then over (if points > psPoints s then "chart points" else "shapes") >> pure False
          else do
            put s { psPoints = psPoints s - points, psShapes = psShapes s - shapes
                  , psChartBytes = psChartBytes s - newBytes
                  , psChartSeen = foldr S.insert (psChartSeen s) newParts }
            pure True
  where
    over what = note ("the document has more " ++ what ++ " than are shown; the rest are placeholders")
    shapeLike d = case elName d of
      QName NsWps "wsp" -> True
      QName NsWpg "grpSp" -> True
      QName NsWpg "wgp" -> True
      QName NsPic "pic" -> True
      QName NsA "graphicFrame" -> True
      QName NsDsp "sp" -> True
      QName NsDsp "grpSp" -> True
      QName NsV l -> l `elem` ["shape", "rect", "roundrect", "oval", "line", "group", "polyline", "arc", "curve", "image"]
      _ -> False

-- Occurrences of an element named @<prefix:sp@ (followed by a space, @>@ or
-- @/@): a cheap count of a cached SmartArt drawing's shapes.
spCount :: BS.ByteString -> Int
spCount = go 0
  where
    go !n b = case BS.breakSubstring ":sp" b of
      (_, r) | BS.null r -> n
             | otherwise ->
                 let after = BS.drop 3 r
                     n' = case BS.uncons after of
                       Just (c, _) | c == 32 || c == 62 || c == 47 -> n + 1
                       _ -> n
                 in go n' after

selfAndDescendants :: Element -> [Element]
selfAndDescendants e = e : concatMap selfAndDescendants (childElems e)

-- The cached-drawing part of a SmartArt reference, by the hop
-- "Cmedit.DocxDraw" makes: @r:dm@ to the data part, its
-- @dsp:dataModelExt\/\@relId@ through the referring part's relationships,
-- else the referring part's first @diagramDrawing@ relationship.
smartArtPart :: Env -> Ctx -> Element -> Maybe Text
smartArtPart env cx el =
  let viaData = do
        dm <- attr NsR "dm" el
        RelPart dataPart _ <- Just (cxRels cx dm)
        rid <- evDataExt env dataPart
        RelPart p _ <- Just (cxRels cx rid)
        Just p
      firstDrawing = case [ p | RelPart p _ <- relsOfKind (evIdx env) (cxPart cx) (cxRelList cx) "diagramDrawing" ] of
        (p : _) -> Just p
        [] -> Nothing
  in case viaData of
       Just p -> Just p
       Nothing -> firstDrawing

-- What the child of an @a:graphicData@ is.
graphicObject :: Env -> Ctx -> Twip64 -> Twip64 -> Element -> (Object, [String])
graphicObject env cx w h g
  | elIs NsPic "pic" g = case parsePicture de g of
      Just r -> (ObjImage r, [])
      Nothing -> drawingOr "Picture"
  | elIs NsC "chart" g = chartRef env (cxRels cx) g
  | elNs g == NsDgm = drawingOr "SmartArt"
  | elNs g `elem` [NsWps, NsWpg, NsWpc, NsLc, NsDsp] = drawingOr "Drawing"
  | elLocal g == "chart" = (ObjPlaceholder "Chart", ["extended chart types are not shown"])
  | otherwise = (ObjPlaceholder "Object", ["some embedded objects are not shown"])
  where
    de = drawEnv env cx
    drawingOr lbl = case parseDrawing de w h g of
      (Just d, ns) -> (ObjDrawing d, ns)
      (Nothing, ns) -> (ObjPlaceholder lbl, ns ++ [T.unpack lbl ++ " objects are not shown"])

-- 'graphicObject' with the budget charged and SmartArt memoised: a
-- SmartArt is parsed once per (referring part, data part, extent), however
-- many times it is placed.
graphicObjectP :: Env -> Ctx -> Twip64 -> Twip64 -> Element -> P (Object, [String])
graphicObjectP env cx w h g = do
  ok <- chargeObject env cx g
  if not ok then pure (ObjPlaceholder (placeholderLabel g), []) else
    if elNs g == NsDgm
      then do
        let key = (cxPart cx, fromMaybe T.empty (attr NsR "dm" g >>= relPartName . cxRels cx), w, h)
        memo <- gets psSmart
        case M.lookup key memo of
          Just r -> pure r
          Nothing -> do
            let r = graphicObject env cx w h g
            modify' $ \s -> s { psSmart = M.insert key r (psSmart s) }
            pure r
      else pure (graphicObject env cx w h g)
  where
    relPartName t = case t of
      RelPart p _ -> Just p
      _ -> Nothing

placeholderLabel :: Element -> Text
placeholderLabel g
  | elIs NsC "chart" g = "Chart"
  | elNs g == NsDgm = "SmartArt"
  | elIs NsPic "pic" g = "Picture"
  | otherwise = "Drawing"

-- @w:drawing@: its @wp:inline@ and @wp:anchor@ wrappers.
drawingEl :: Env -> Ctx -> RunKey -> Element -> P ()
drawingEl env cx rk e = mapM_ one (childElems e)
  where
    one wr
      | hiddenDoc wr = pure ()
      | elIs NsWp "inline" wr = do
          let (w, h) = extentOf wr
          (obj, ns) <- maybe (pure (ObjPlaceholder "Object", [])) (graphicObjectP env cx w h) (graphicChild wr)
          notes ns
          emitItem rk (XObj w h obj)
      | elIs NsWp "anchor" wr = do
          let (w, h) = extentOf wr
          (obj, ns) <- maybe (pure (ObjPlaceholder "Object", [])) (graphicObjectP env cx w h) (graphicChild wr)
          let (fo, ns2) = anchorFloat wr w h obj
          notes (ns ++ ns2)
          emitFloat cx rk fo
      | otherwise = pure ()
    hiddenDoc wr = maybe False (\d -> maybe False (readOnOff . Just) (ownAttr "hidden" d)) (child NsWp "docPr" wr)

extentOf :: Element -> (Twip64, Twip64)
extentOf wr = case child NsWp "extent" wr of
  Just x -> (dim "cx" x, dim "cy" x)
  Nothing -> (0, 0)
  where dim n x = max 0 (fromMaybe 0 (ownAttr n x >>= readEmu))

graphicChild :: Element -> Maybe Element
graphicChild wr = case descend [(NsA, "graphic"), (NsA, "graphicData")] wr of
  Just gd -> case childElems gd of
    (c : _) -> Just c
    [] -> Nothing
  Nothing -> Nothing

anchorFloat :: Element -> Twip64 -> Twip64 -> Object -> (FloatObj, [String])
anchorFloat wr w h obj =
  let onA n d = maybe d (readOnOff . Just) (ownAttr n wr)
      dist n = max 0 (min maxIndent (fromMaybe 0 (ownAttr n wr >>= readEmu)))
      simple = onA "simplePos" False
      sp = child NsWp "simplePos" wr
      spos n = fromMaybe 0 (sp >>= ownAttr n >>= readEmu)
      pos tag dflt = case child NsWp tag wr of
        Nothing -> (FloatPos dflt (FpOffset 0), [])
        Just p ->
          let rel = maybe dflt relOf (ownAttr "relativeFrom" p)
          in case (child NsWp "posOffset" p, child NsWp "align" p) of
               (Just o, _) -> (FloatPos rel (FpOffset (clampTwip64 (fromMaybe 0 (readEmu (textOf o))))), [])
               (_, Just a) -> (FloatPos rel (FpAlign (alignOf (T.strip (textOf a)))), [])
               _ -> (FloatPos rel (FpOffset 0), ["percentage float positions are shown at the anchor"])
      (ph, n1) = if simple then (FloatPos RelPage (FpOffset (spos "x")), []) else pos "positionH" RelColumn
      (pv, n2) = if simple then (FloatPos RelPage (FpOffset (spos "y")), []) else pos "positionV" RelParagraph
      side x = case ownAttr "wrapText" x of
        Just "left" -> WsLeft
        Just "right" -> WsRight
        Just "largest" -> WsLargest
        _ -> WsBoth
      (wrap, n3) = case [ x | x <- childElems wr, elNs x == NsWp, "wrap" `T.isPrefixOf` elLocal x ] of
        (x : _) -> case elLocal x of
          "wrapSquare" -> (WrapSquare (side x), [])
          "wrapTight" -> (WrapTight (side x), ["tight text wrap is approximated by the bounding box"])
          "wrapThrough" -> (WrapThrough (side x), ["tight text wrap is approximated by the bounding box"])
          "wrapTopAndBottom" -> (WrapTopBottom, [])
          _ -> (WrapNone, [])
        [] -> (WrapNone, [])
      z = maybe 0 (max 0 . min 2147483647) (ownAttr "relativeHeight" wr >>= readInt)
  in ( FloatObj
         { foPosH = ph, foPosV = pv, foW = w, foH = h
         , foDistT = dist "distT", foDistB = dist "distB", foDistL = dist "distL", foDistR = dist "distR"
         , foWrap = wrap, foBehind = onA "behindDoc" False, foZ = z
         , foLayoutInCell = onA "layoutInCell" True, foAllowOverlap = onA "allowOverlap" True
         , foObject = obj }
     , n1 ++ n2 ++ n3 )
  where
    relOf r = case T.strip r of
      "page" -> RelPage; "margin" -> RelMargin; "column" -> RelColumn
      "paragraph" -> RelParagraph; "line" -> RelLine; "character" -> RelCharacter
      "leftMargin" -> RelLeftMargin; "rightMargin" -> RelRightMargin
      "topMargin" -> RelTopMargin; "bottomMargin" -> RelBottomMargin
      "insideMargin" -> RelInsideMargin; "outsideMargin" -> RelOutsideMargin
      _ -> RelColumn
    alignOf a = case a of
      "left" -> FaStart; "top" -> FaStart; "center" -> FaCenter
      "right" -> FaEnd; "bottom" -> FaEnd; "inside" -> FaInside; "outside" -> FaOutside
      _ -> FaStart

-- @w:pict@ \/ @w:object@: VML.
vmlEl :: Env -> Ctx -> RunKey -> Element -> P ()
vmlEl env cx rk e = do
  ok <- chargeObject env cx e
  if ok then vmlEl' env cx rk e else pure ()

vmlEl' :: Env -> Ctx -> RunKey -> Element -> P ()
vmlEl' env cx rk e = case parseVml (drawEnv env cx) e of
  (Just (VmlInline w h obj), ns) -> notes ns >> emitItem rk (XObj (max 0 w) (max 0 h) obj)
  (Just (VmlFloat fo), ns) -> notes ns >> emitFloat cx rk fo
  (Nothing, ns) -> do
    notes ns
    let isObj = elIs NsW "object" e
        styled = [ st | x <- vmlShapes e, Just st <- [attr NsNone "style" x] ]
        props st = [ (T.toLower (T.strip k), T.strip (T.drop 1 v)) | kv <- T.splitOn ";" st
                   , let (k, v) = T.breakOn ":" kv, not (T.null v) ]
    case styled of
      (st : _) -> do
        let ps = props st
            len k = fromMaybe 0 (lookup k ps >>= readUniversal)
            absolute = lookup "position" ps == Just "absolute"
        if absolute || len "width" <= 0 || len "height" <= 0
          then note "some VML drawings are not shown"
          else do
            note (if isObj then "embedded objects without a preview are shown as placeholders"
                  else "some VML drawings are shown as placeholders")
            emitItem rk (XObj (min maxIndent (len "width")) (min maxIndent (len "height"))
                               (ObjPlaceholder (if isObj then "Embedded object" else "Drawing")))
      [] -> note "some VML drawings are not shown"
  where
    vmlShapes x = take 64 [ c | c <- descendants x, elNs c == NsV ]
    descendants x = concatMap (\c -> c : descendants c) (childElems x)

------------------------------------------------------------------------------
-- Resolution

internFonts :: RunProps -> P RunProps
internFonts rp = do
  let RunFonts a h e c hint = rpFonts rp
      key = (a, h, e, c, case hint of HintDefault -> 0; HintEastAsia -> 1; HintCs -> 2)
  s <- get
  case M.lookup key (psFonts s) of
    Just f -> pure rp { rpFonts = f }
    Nothing -> do
      put s { psFonts = M.insert key (rpFonts rp) (psFonts s) }
      pure rp

internRun :: RunProps -> P RunProps
internRun rp0 = do
  rp <- internFonts rp0
  let k = show rp
  s <- get
  case M.lookup k (psShowR s) of
    Just x -> pure x
    Nothing -> put s { psShowR = M.insert k rp (psShowR s) } >> pure rp

internMergedRun :: Env -> RPr -> P RunProps
internMergedRun env m = do
  s <- get
  case M.lookup m (psMergedR s) of
    Just rp -> pure rp
    Nothing -> do
      rp <- internRun (finalRun (evTheme env) m)
      modify' $ \s' -> s' { psMergedR = M.insert m rp (psMergedR s') }
      pure rp

-- A run's properties: document defaults, then the paragraph style and the
-- table style's conditional formatting (the table style above the default
-- paragraph style, below any other: Word's order), then the character
-- style, then the direct properties.
resolveRun :: Env -> CondCtx -> Text -> RPr -> P RunProps
resolveRun env cc sid d = do
  s <- get
  let key = (ccKey cc, sid, d)
  case M.lookup key (psMemoR s) of
    Just rp -> pure rp
    Nothing -> do
      let st = evStyles env
          paraR = esR (effStyle st sid)
          isDef = Just sid == stDefaultPar st || T.null sid
          charR = esR (effStyle st (charStyleId st (rStyle d)))
          layers = if isDef then [paraR, ccR cc] else [ccR cc, paraR]
          merged0 = stDefRPr st <> mconcat layers <> charR <> d
          merged = toggleStyles (stDefRPr st) (layers ++ [charR]) d merged0
      rp <- internMergedRun env merged
      modify' $ \s' -> s' { psMemoR = M.insert key rp (psMemoR s') }
      pure rp

-- | ECMA-376 §17.7.3's toggle properties (bold, italic, caps, small caps,
-- strike, double strike, vanish): across the style hierarchy (table,
-- paragraph and character styles) each style that turns one on /toggles/
-- it, so a bold character style in a bold paragraph style gives plain
-- text, as Word and LibreOffice draw it; one that says false turns it off.
-- The document defaults are the starting value and direct formatting is
-- absolute. Within one style's
-- basedOn chain the ordinary override still applies ('effStyle').
toggleStyles :: RPr -> [RPr] -> RPr -> RPr -> RPr
toggleStyles base layers direct merged = merged
  { rB = pick rB, rI = pick rI, rCaps = pick rCaps, rSmall = pick rSmall
  , rStrike = pick rStrike, rDStrike = pick rDStrike, rVanish = pick rVanish }
  where
    pick f = case f direct of
      Just v -> Just v
      Nothing ->
        -- A style that says true toggles; one that says false turns the
        -- property off (a non-bold character style in a bold paragraph).
        let step acc l = case f l of
              Just True -> not acc
              Just False -> False
              Nothing -> acc
            v = foldl' step (fromMaybe False (f base)) layers
        in if any (isJust . f) (base : layers) then Just v else Nothing

withAuto :: Maybe Color -> RunProps -> P RunProps
withAuto auto rp = case auto of
  Just c | rpColor rp == Nothing -> internRun rp { rpColor = Just c }
  _ -> pure rp

styleNum :: Text -> P Int
styleNum sid
  | T.null sid = pure 0
  | otherwise = do
      s <- get
      case M.lookup sid (psStyleIds s) of
        Just i -> pure i
        Nothing -> do
          let i = M.size (psStyleIds s) + 1
          put s { psStyleIds = M.insert sid i (psStyleIds s) }
          pure i

resolvePPr :: Env -> CondCtx -> Text -> Maybe PPr -> PPr -> P ParProps
resolvePPr env cc sid lab d = do
  s <- get
  let key = (ccKey cc, sid, lab, d)
  case M.lookup key (psMemoP s) of
    Just pp -> pure pp
    Nothing -> do
      let st = evStyles env
          paraP = esP (effStyle st sid)
          isDef = Just sid == stDefaultPar st || T.null sid
          merged = stDefPPr st <> (if isDef then paraP <> ccP cc else ccP cc <> paraP)
                   <> fromMaybe emptyPPr lab <> d
      n <- styleNum sid
      let pp0 = (finalPar merged) { ppStyle = n }
          k = show pp0
      s' <- get
      pp <- case M.lookup k (psShowP s') of
        Just x -> pure x
        Nothing -> put s' { psShowP = M.insert k pp0 (psShowP s') } >> pure pp0
      modify' $ \s2 -> s2 { psMemoP = M.insert key pp (psMemoP s2) }
      pure pp

resolvePar :: Env -> CondCtx -> Maybe Color -> RawPar -> P Par
resolvePar env cc auto rp = do
  let sid = rpStyleId rp
  pp <- resolvePPr env cc sid (fmap liPPr (rpLabel rp)) (rpDirect rp)
  mark <- resolveRun env cc sid (rpMarkR rp) >>= withAuto auto
  label <- case rpLabel rp of
    Nothing -> pure Nothing
    Just li -> do
      lp <- resolveRun env cc sid (rpMarkR rp <> liRPr li) >>= withAuto auto
      pure (Just (ListLabel (liText li) lp (liSuffix li) (liAlign li) (liLevel li)))
  inls <- mapM (resolveInl env cc sid auto mark) (rpInl rp)
  pure Par
    { parProps = pp, parOrd = rpOrd rp, parList = label, parMark = mark
    , parInlines = Seq.fromList (cutRuns (mergeRuns inls))
    , parFloats = Seq.fromList (rpFloats rp) }

resolveInl :: Env -> CondCtx -> Text -> Maybe Color -> RunProps -> RawInl -> P Inline
resolveInl env cc sid auto mark (RawInl rk item) = do
  rp <- resolveRun env cc sid rk >>= withAuto auto
  case item of
    XText t -> pure (IRun rp t)
    XTab -> pure (ITab rp)
    XPTab p -> pure (IPTab rp p)
    XBreak b -> pure (IBreak rp b)
    XField d f c -> pure (IField rp d f c)
    XObj w h o -> pure (IObject (InlineObj rp w h o))
    XFoot i m -> pure (IFootnoteRef rp i m)
    XEndn i m -> pure (IEndnoteRef rp i 0 m)
    XMark -> pure (INoteMark rp)
    XAnchor i -> pure (IAnchor i)
    XMath el -> do
      let display = elIs NsM "oMathPara" el
          base = if display then mark else rp
          menv = MathParseEnv { meBase = base, meMathFont = evMathFont env
                              , meRunProps = overlayRPr env }
      case parseMath menv el of
        (Just ma, ns) -> notes ns >> pure (IObject (InlineObj rp 0 0 (ObjMath ma)))
        (Nothing, ns) -> do
          notes (ns ++ ["some equations are shown as placeholders"])
          let chars = max 1 (T.length (textOf el))
              sz = fromIntegral (rpSizeHp base) / 2 :: Double
              w = ptToTwip64 (min 1500 (fromIntegral chars * sz * 0.55))
              h = ptToTwip64 (sz * 1.3)
          pure (IObject (InlineObj rp w h (ObjPlaceholder "Equation")))

-- A @w:rPr@ met inside a math run, applied over inherited properties
-- (its character style first).
overlayRPr :: Env -> RunProps -> Element -> RunProps
overlayRPr env base el =
  let st = evStyles env
      d = readRPr (th0 env) el
      p = (case rStyle d of
             Just s | Just sd <- styleOf st s, sdType sd == "character" -> esR (effStyle st s)
             _ -> emptyRPr) <> d
      ti = evTheme env
      font slot old = case slot p of
        Just (FrName n) -> n
        Just (FrTheme t) -> let n = themeFontName ti t in if T.null n then old else n
        Nothing -> old
      RunFonts a h e c hint = rpFonts base
      r = finalRun ti p
      pick f g = maybe (g base) (const (g r)) (f p)
  in base
       { rpFonts = RunFonts (font rAscii a) (font rHAnsi h) (font rEA e) (font rCs c)
                            (maybe hint (const (rfHint (rpFonts r))) (rHint p))
       , rpSizeHp = pick rSize rpSizeHp
       , rpBold = pick rB rpBold, rpItalic = pick rI rpItalic
       , rpUnderline = pick rUl rpUnderline, rpUlColor = pick rUlColor rpUlColor
       , rpStrike = if isJust (rStrike p) || isJust (rDStrike p) then rpStrike r else rpStrike base
       , rpColor = pick rColor rpColor, rpHighlight = pick rHighlight rpHighlight
       , rpShade = pick rShade rpShade, rpVertAlign = pick rVert rpVertAlign
       , rpPosition = pick rPos rpPosition
       , rpCaps = if isJust (rCaps p) || isJust (rSmall p) then rpCaps r else rpCaps base
       , rpSpacing = pick rSpacing rpSpacing, rpScale = pick rScale rpScale
       , rpKernHp = pick rKern rpKernHp, rpBorder = pick rBorder rpBorder
       , rpRtl = pick rRtl rpRtl }

-- Adjacent text runs with equal properties become one.
mergeRuns :: [Inline] -> [Inline]
mergeRuns = go
  where
    go (IRun a t : rest) =
      let (same, rest') = spanRuns a rest
      in IRun a (if null same then t else T.concat (t : same)) : go rest'
    go (x : rest) = x : go rest
    go [] = []
    spanRuns a (IRun b u : r) | a == b = let (us, r') = spanRuns a r in (u : us, r')
    spanRuns _ r = ([], r)

-- Runs longer than 'maxRunChars' cut into pieces, a cut moving back so the
-- next piece never begins with a combining mark.
cutRuns :: [Inline] -> [Inline]
cutRuns = concatMap one
  where
    one (IRun rp t) = [ IRun rp p | p <- cutText t, not (T.null p) ]
    one x = [x]

cutText :: Text -> [Text]
cutText t
  | T.length t <= maxRunChars = [t]
  | otherwise =
      let (a, b) = T.splitAt maxRunChars t
      in case T.uncons b of
           Just (c, _) | isCombining c ->
             let a' = T.dropWhileEnd isCombining a
                 p = T.length a' - 1
             in if p <= 0 then T.copy a : cutText b
                else let (x, y) = T.splitAt p t in T.copy x : cutText y
           _ -> T.copy a : cutText b
  where
    isCombining c = (c >= '\x0300' && c <= '\x036F') || (c >= '\x20D0' && c <= '\x20FF')
                    || (c >= '\xFE00' && c <= '\xFE0F') || c == '\x200D'

------------------------------------------------------------------------------
-- Tables

data RawCell = RawCell
  { rcTc     :: !TcP
  , rcSpan   :: !Int
  , rcV      :: !(Maybe Bool)   -- ^ @w:vMerge@: restart ('True') or continue ('False').
  , rcH      :: !Bool           -- ^ @w:hMerge@ continue.
  , rcW      :: !TblWidth
  , rcBlocks :: !(Seq RawBlock)
  }

data RawRow = RawRow
  { rwCells  :: !(Seq RawCell)
  , rwHeader :: !Bool
  , rwCant   :: !Bool
  , rwHeight :: !RowHeight
  , rwBefore :: !Int
  , rwAfter  :: !Int
  }

data ResCell = ResCell
  { xcTc :: !TcP, xcSpan :: !Int, xcV :: !(Maybe Bool), xcH :: !Bool, xcW :: !TblWidth
  , xcBlocks :: !(Seq Block) }

data ResRow = ResRow
  { xrCells :: ![ResCell], xrHeader :: !Bool, xrCant :: !Bool, xrHeight :: !RowHeight
  , xrBefore :: !Int, xrAfter :: !Int }

data TblAcc = TblAcc
  { taPr   :: !TblP
  , taGrid :: ![Twip64]
  , taRows :: !(Seq ResRow)
  , taPend :: !(Maybe RawRow)
  , taN    :: !Int
  }

transparentQ :: QName -> Bool
transparentQ (QName ns l) = case ns of
  NsW -> l `elem` ["sdt", "sdtContent", "customXml", "ins", "moveTo", "smartTag"]
  _ -> False

widthOf :: Maybe Text -> Maybe Text -> TblWidth
widthOf ty w = case fmap T.strip ty of
  Just "pct" -> maybe TwAuto (TwPct . max 0 . min 50000) (w >>= readPct50)
  Just "auto" -> TwAuto
  Just "nil" -> TwAuto
  _ -> maybe TwAuto (TwDxa . max 0 . min maxTwip64) (w >>= readTwips)

table :: Env -> Ctx -> P (Maybe Table)
table env cx = do
  ok <- countBlock
  if not ok then skipCounting cx >> pure Nothing else do
    dropEv
    acc <- childLoop (tblH env cx) (TblAcc emptyTblP [] Seq.empty Nothing 0)
    acc' <- flushRow env cx acc True
    finishTable env acc'

tblH :: Env -> Ctx -> TblAcc -> NsEvent -> P TblAcc
tblH env cx acc ev = case ev of
  NsStart q _ _
    | q == QName NsW "tblPr" -> do
        me <- takeTree parBudget
        let tp = maybe emptyTblP (readTblPr (th0 env)) me
        when (tFloating tp) (note "floating tables are laid out in the flow")
        pure acc { taPr = tp }
    | q == QName NsW "tblGrid" -> do
        me <- takeTree parBudget
        let ws = [ max 0 (min maxIndent w) | Just g <- [me], c <- children NsW "gridCol" g
                 , let w = fromMaybe 0 (ownAttr "w" c >>= readTwips) ]
        when (length ws > maxTableCols) (note "tables wider than 63 columns are cut")
        pure acc { taGrid = take maxTableCols ws }
    | q == QName NsW "tr" -> do
        acc1 <- flushRow env cx acc False
        row <- rawRow env cx
        pure acc1 { taPend = Just row }
    | q == QName NsMc "AlternateContent" -> alternate cx (\cx' a -> childLoop (tblH env cx') a) acc
    | transparentQ q -> dropEv >> childLoop (tblH env cx) acc
    | canonicalSkipped q -> dropElem >> pure acc
    | otherwise -> skipCounting cx >> pure acc
  _ -> dropEv >> pure acc

rawRow :: Env -> Ctx -> P RawRow
rawRow env cx = do
  dropEv
  childLoop trH (RawRow Seq.empty False False RhAuto 0 0)
  where
    trH acc ev = case ev of
      NsStart q _ _
        | q == QName NsW "trPr" -> do
            me <- takeTree parBudget
            pure (maybe acc (trPr acc) me)
        | q == QName NsW "tc" -> do
            c <- rawCell env cx
            pure acc { rwCells = rwCells acc Seq.|> c }
        | q == QName NsMc "AlternateContent" -> alternate cx (\_ a -> childLoop trH a) acc
        | transparentQ q -> dropEv >> childLoop trH acc
        | canonicalSkipped q -> dropElem >> pure acc
        | otherwise -> skipCounting cx >> pure acc
      _ -> dropEv >> pure acc
    trPr acc e =
      let on n = maybe False (readOnOff . valOf) (child NsW n e)
          int n = max 0 (min maxTableCols (fromMaybe 0 (childVal NsW n e >>= readInt)))
          height = case child NsW "trHeight" e of
            Nothing -> RhAuto
            Just h -> case fromMaybe 0 (ownAttr "val" h >>= readTwips) of
              v | v <= 0 -> RhAuto
                | otherwise -> case ownAttr "hRule" h of
                    Just "exact" -> RhExact (min maxIndent v)
                    Just "auto" -> RhAuto
                    _ -> RhAtLeast (min maxIndent v)
      in acc { rwHeader = on "tblHeader", rwCant = on "cantSplit", rwHeight = height
             , rwBefore = int "gridBefore", rwAfter = int "gridAfter" }

rawCell :: Env -> Ctx -> P RawCell
rawCell env cx = do
  dropEv
  skipTexts
  m <- peekEv
  tc <- case m of
    Just (NsStart q _ _) | q == QName NsW "tcPr" -> takeTree parBudget
    _ -> pure Nothing
  blocks <- childLoop (blockH env cx { cxTbl = cxTbl cx + 1 } (\a b -> pure (a Seq.|> b))) Seq.empty
  blocks' <- if Seq.null blocks
    then do
      o <- lastOrd cx
      let sid = fromMaybe T.empty (stDefaultPar (evStyles env))
      pure (Seq.singleton (RBPar (RawPar o sid emptyPPr emptyRPr Nothing [] [] Nothing)))
    else pure blocks
  let tcp = maybe emptyTcP (readTcPr (th0 env)) tc
      span' = maybe 1 (max 1 . min maxTableCols) (tc >>= childVal NsW "gridSpan" >>= readInt)
      vm = case tc >>= child NsW "vMerge" of
        Nothing -> Nothing
        Just v -> Just (valOf v == Just "restart")
      hm = case tc >>= child NsW "hMerge" of
        Just h -> valOf h /= Just "restart"
        Nothing -> False
      w = case tc >>= child NsW "tcW" of
        Just e -> widthOf (ownAttr "type" e) (ownAttr "w" e)
        Nothing -> TwAuto
  when (span' > 1 && maybe False (> maxTableCols) (tc >>= childVal NsW "gridSpan" >>= readInt))
    (note "tables wider than 63 columns are cut")
  pure (RawCell tcp span' vm hm w blocks')
  where
    skipTexts = do
      m <- peekEv
      case m of
        Just (NsText _) -> dropEv >> skipTexts
        _ -> pure ()

-- The table style a table uses and its look.
tableStyle :: Env -> TblP -> (Text, EffStyle)
tableStyle env tp =
  let st = evStyles env
      sid = case tStyle tp of
        Just s | Just sd <- styleOf st s, sdType sd == "table" -> s
        _ -> fromMaybe T.empty (stDefaultTbl st)
  in (sid, effStyle st sid)

flushRow :: Env -> Ctx -> TblAcc -> Bool -> P TblAcc
flushRow env cx acc isLast = case taPend acc of
  Nothing -> pure acc
  Just row -> do
    let (sid, eff) = tableStyle env (taPr acc)
        tp = esT eff <> taPr acc
        look = fromMaybe 0x04A0 (tLook tp)
        rb = fromMaybe 1 (tRowBand tp)
        cb = fromMaybe 1 (tColBand tp)
        r = taN acc
        cells = toList (rwCells row)
        n = length cells
        base = CondP (esP eff) (esR eff) (esT eff) (esC eff)
    res <- forM (zip [0 ..] cells) $ \(c, cell) -> do
      let conds = condTypes look rb cb r isLast c (c == n - 1)
          mask = foldl' (.|.) 0 [ condBit k | k <- conds ]
          cp = foldl' (<>) base [ cd | k <- conds, Just cd <- [M.lookup k (esConds eff)] ]
          cc = CondCtx (sid, mask) (cpP cp) (cpR cp)
      blocks <- traverse (resolveBlock env cc (cxAuto cx)) (rcBlocks cell)
      pure (ResCell (cpC cp <> rcTc cell) (rcSpan cell) (rcV cell) (rcH cell) (rcW cell) blocks)
    let rr = ResRow res (rwHeader row) (rwCant row) (rwHeight row) (rwBefore row) (rwAfter row)
    pure acc { taRows = taRows acc Seq.|> rr, taPend = Nothing, taN = r + 1 }

-- The conditional formats that apply to a cell, lowest priority first.
condTypes :: Int -> Int -> Int -> Int -> Bool -> Int -> Bool -> [Text]
condTypes look rb cb r lastRow c lastCol =
  let on b = look .&. b /= 0
      fr = on 0x20 && r == 0
      lr = on 0x40 && lastRow
      fc = on 0x80 && c == 0
      lc = on 0x100 && lastCol
      vband = [ if even ((c - (if on 0x80 then 1 else 0)) `div` cb) then "band1Vert" else "band2Vert"
              | not (on 0x400), not fc, not lc ]
      hband = [ if even ((r - (if on 0x20 then 1 else 0)) `div` rb) then "band1Horz" else "band2Horz"
              | not (on 0x200), not fr, not lr ]
  in ["wholeTable"] ++ vband ++ hband
     ++ [ "lastCol" | lc ] ++ [ "firstCol" | fc ] ++ [ "lastRow" | lr ] ++ [ "firstRow" | fr ]
     ++ [ "swCell" | lr && fc ] ++ [ "seCell" | lr && lc ] ++ [ "nwCell" | fr && fc ] ++ [ "neCell" | fr && lc ]

condBit :: Text -> Int
condBit k = case k of
  "wholeTable" -> 1; "band1Vert" -> 2; "band2Vert" -> 4; "band1Horz" -> 8; "band2Horz" -> 16
  "lastCol" -> 32; "firstCol" -> 64; "lastRow" -> 128; "firstRow" -> 256
  "swCell" -> 512; "seCell" -> 1024; "nwCell" -> 2048; "neCell" -> 4096
  _ -> 0

finishTable :: Env -> TblAcc -> P (Maybe Table)
finishTable env acc = do
  let (_, eff) = tableStyle env (taPr acc)
      tp = esT eff <> taPr acc
      rows0 = map hmerge (toList (taRows acc))
      need = maximum (1 : [ xrBefore r + sum (map xcSpan (xrCells r)) + xrAfter r | r <- rows0 ])
      grid0 = taGrid acc
      -- A declared grid is authoritative: spans are clamped to it, and it
      -- grows only for rows with more cells than it has columns. With no
      -- grid, the cells' spans define it.
      needCells = maximum (1 : [ xrBefore r + length (xrCells r) + xrAfter r | r <- rows0 ])
      ngrid | null grid0 = max 1 (min maxTableCols need)
            | otherwise = max 1 (min maxTableCols (max (length grid0) needCells))
      dflt | not (null grid0) = sum grid0 `div` fromIntegral (length grid0)
           | otherwise = case [ w `div` fromIntegral (xcSpan c) | r <- rows0, c <- xrCells r, TwDxa w <- [xcW c], w > 0 ] of
               (w : _) -> w
               [] -> twipsT 1440
      grid = take ngrid (grid0 ++ repeat dflt)
      -- Absolute grid positions; cells past the grid are dropped.
      place r =
        let before = min (ngrid - 1) (xrBefore r)
            go _ [] = []
            go cur (c : cs)
              | cur >= ngrid = []
              | otherwise = let s = max 1 (min (xcSpan c) (ngrid - cur)) in (cur, s, c) : go (cur + s) cs
            cells = go before (xrCells r)
            end = case reverse cells of
              ((g, s, _) : _) -> g + s
              [] -> before
        in (r { xrBefore = before, xrAfter = max 0 (min (xrAfter r) (ngrid - end)) }, cells)
      placed0 = map place rows0
      cutCells = or [ length cs < length (xrCells r) | (r, cs) <- placed0 ]
      placed = [ p | p@(_, cs) <- placed0, not (null cs) ]
      nrows = length placed
  when cutCells (note "tables wider than 63 columns are cut")
  if nrows == 0 then pure Nothing else do
    let -- vMerge: origins and covered cells.
        vm = vmerge (zip [0 ..] (map snd placed))
        lastRow = nrows - 1
        sideB own fromT = maybe (maybe noBorder finalBorder fromT) finalBorder own
        mkCell r n (c, (g, s, x)) =
          let st = M.findWithDefault 1 (r, c) vm
              covered = st == 0
              rEnd = if covered then r else r + st - 1
              tc = xcTc x
              mar f t d = fromMaybe d (f tc `orM` t tp)
              shade = case cShd tc `orM` tShd tp of
                Just ci -> unpackColor ci
                Nothing -> Nothing
          in Cell
               { cellGridCol = g, cellGridSpan = s, cellRowSpan = st
               , cellWidth = xcW x
               , cellMar = CellMargins (mar cMarT tMarT 0) (mar cMarL tMarL (twipsT 108))
                                       (mar cMarB tMarB 0) (mar cMarR tMarR (twipsT 108))
               , cellBorders = CellBorders
                   { cbTop = sideB (cTop tc) (if r == 0 then tTop tp else tInsideH tp)
                   , cbLeft = sideB (cLeft tc) (if c == 0 then tLeft tp else tInsideV tp)
                   , cbBottom = sideB (cBottom tc) (if rEnd >= lastRow then tBottom tp else tInsideH tp)
                   , cbRight = sideB (cRight tc) (if c == n - 1 then tRight tp else tInsideV tp)
                   , cbTl2br = maybe noBorder finalBorder (cTl2br tc)
                   , cbTr2bl = maybe noBorder finalBorder (cTr2bl tc) }
               , cellShade = if covered then Nothing else shade
               , cellVAlign = case cVAlign tc of
                   Just "center" -> VaCenter
                   Just "bottom" -> VaBottom
                   _ -> VaTop
               , cellTextDir = case cDir tc of
                   Just d | d `elem` ["tbRl", "tbRlV", "rl", "rlV"] -> TdTbRl
                          | d `elem` ["btLr", "lr"] -> TdBtLr
                   _ -> TdLrTb
               , cellNoWrap = fromMaybe False (cNoWrap tc)
               , cellBlocks = if covered then Seq.empty else xcBlocks x }
        rows = [ Row { rowCells = Seq.fromList (map (mkCell r (length cs)) (zip [0 ..] cs))
                     , rowHeader = xrHeader rr && all (xrHeader . fst) (take r placed)
                     , rowCantSplit = xrCant rr, rowHeight = xrHeight rr
                     , rowGridBefore = xrBefore rr, rowGridAfter = xrAfter rr }
               | (r, (rr, cs)) <- zip [0 ..] placed ]
        bd f = maybe noBorder finalBorder (f tp)
    pure (Just Table
      { tblGrid = grid
      , tblWidth = case tWidth tp of
          Just (ty, w) -> widthOf (Just ty) (Just w)
          Nothing -> TwAuto
      , tblLayout = if tLayout tp == Just "fixed" then TblFixed else TblAutoFit
      , tblAlign = case tJc tp of
          Just "center" -> AlCenter
          Just "right" -> AlRight
          Just "end" -> AlRight
          _ -> AlLeft
      , tblIndent = fromMaybe 0 (tInd tp)
      , tblCellSpacing = fromMaybe 0 (tSpacing tp)
      , tblBorders = BoxBorders (bd tTop) (bd tLeft) (bd tBottom) (bd tRight)
      , tblRows = Seq.fromList rows })
  where
    orM (Just a) _ = Just a
    orM Nothing b = b
    -- A legacy horizontal merge folds into the cell before it.
    hmerge r = r { xrCells = go (xrCells r) }
      where
        go (a : b : rest) | xcH b = go (a { xcSpan = min maxTableCols (xcSpan a + xcSpan b) } : rest)
        go (a : rest) = a : go rest
        go [] = []

-- Row spans of vertically merged cells: (row, cell index) to the span of
-- an origin, 0 for a covered cell; absent means 1.
vmerge :: [(Int, [(Int, Int, ResCell)])] -> M.Map (Int, Int) Int
vmerge rows = snd (foldl' row (IM.empty, M.empty) rows)
  where
    -- active merges by grid column: (origin row, origin cell, span)
    row (active, out) (r, cells) = foldl' (cell r) (active, out) (zip [0 ..] cells)
    cell r (active, out) (c, (g, s, x)) = case xcV x of
      Just False | Just (orow, ocell, os) <- IM.lookup g active, os == s ->
        (active, M.insert (r, c) 0 (M.adjust (+ 1) (orow, ocell) out))
      Just _ -> (IM.insert g (r, c, s) (clear g s active), M.insert (r, c) 1 out)
      Nothing -> (clear g s active, out)
    clear g s active = IM.filterWithKey (\k (_, _, ks) -> k + ks <= g || k >= g + s) active

------------------------------------------------------------------------------
-- Sections

readSect :: Env -> RelLookup -> Element -> (SectProps, [(Bool, HFKind, Text)], [String])
readSect env rels e =
  let d = defaultSectProps
      th = th0 env
      tw n el = ownAttr n el >>= readTwips
      pg = child NsW "pgSz" e
      pw = fromMaybe (spPageW d) (pg >>= tw "w")
      ph = fromMaybe (spPageH d) (pg >>= tw "h")
      mar = child NsW "pgMar" e
      m n dflt = fromMaybe dflt (mar >>= tw n)
      top0 = m "top" (spMarT d)
      bot0 = m "bottom" (spMarB d)
      left = abs (m "left" (spMarL d))
      right = abs (m "right" (spMarR d))
      gutter = max 0 (min maxIndent (m "gutter" 0))
      rtlG = fromMaybe False (onOffChild NsW "rtlGutter" e)
      (l', r', t')
        | siGutterTop (evSet env) = (left, right, abs top0 + gutter)
        | rtlG = (left, right + gutter, abs top0)
        | otherwise = (left + gutter, right, abs top0)
      body = pw - l' - r'
      cols = child NsW "cols" e
      num = maybe 1 (max 1 . min maxTextCols) (cols >>= ownAttr "num" >>= readInt)
      space = max 0 (fromMaybe (twipsT 720) (cols >>= tw "space"))
      equal = maybe True (readOnOff . Just) (cols >>= ownAttr "equalWidth")
      explicit = [ Column (max 0 w) (max 0 (fromMaybe 0 (tw "space" c)))
                 | Just ce <- [cols], c <- take maxTextCols (children NsW "col" ce), Just w <- [tw "w" c] ]
      columns
        | not equal && not (null explicit) = explicit
        | otherwise =
            let n = fromIntegral num
                w = (body - (n - 1) * space) `div` n
            in replicate num (Column w space)
      grid = case child NsW "docGrid" e of
        Nothing -> DocGrid GridNone 0
        Just g -> DocGrid (case ownAttr "type" g of
                             Just "lines" -> GridLines
                             Just "linesAndChars" -> GridLinesAndChars
                             Just "snapToChars" -> GridSnapToChars
                             _ -> GridNone)
                          (max 0 (fromMaybe 0 (tw "linePitch" g)))
      pgn = child NsW "pgNumType" e
      pgNum = PgNum (pgn >>= ownAttr "start" >>= readInt >>= \v -> Just (max 0 (min 32767 v)))
                    (maybe NfDecimal (fst . readNumFmt) (pgn >>= ownAttr "fmt"))
      brk = case childVal NsW "type" e of
        Just "continuous" -> SbContinuous
        Just "evenPage" -> SbEvenPage
        Just "oddPage" -> SbOddPage
        Just "nextColumn" -> SbNextColumn
        _ -> SbNextPage
      valign = case childVal NsW "vAlign" e of
        Just "center" -> PvCenter
        Just "bottom" -> PvBottom
        Just "both" -> PvJustify
        _ -> PvTop
      borders = case child NsW "pgBorders" e of
        Nothing -> Nothing
        Just b ->
          let side n = maybe noBorder (finalBorder . readBdr th) (child NsW n b)
              disp = ownAttr "display" b
          in Just (PageBorders (side "top") (side "left") (side "bottom") (side "right")
                               (ownAttr "offsetFrom" b /= Just "page")
                               (disp == Just "firstPage") (disp == Just "notFirstPage"))
      fpr = fmap (readNoteProps (siFootPr (evSet env))) (child NsW "footnotePr" e)
      epr = fmap (readNoteProps (siEndPr (evSet env))) (child NsW "endnotePr" e)
      bidi = fromMaybe False (onOffChild NsW "bidi" e)
      refs = [ (isH, kind, part)
             | x <- childElems e
             , Just isH <- [case elLocal x of
                              "headerReference" | elNs x == NsW -> Just True
                              "footerReference" | elNs x == NsW -> Just False
                              _ -> Nothing]
             , let kind = case ownAttr "type" x of
                     Just "first" -> HFFirst
                     Just "even" -> HFEven
                     _ -> HFDefault
             , Just rid <- [attr NsR "id" x]
             , RelPart part _ <- [rels rid] ]
      sp = d { spPageW = pw, spPageH = ph
             , spMarL = l', spMarR = r', spMarT = t', spMarB = abs bot0
             , spFixedT = top0 < 0, spFixedB = bot0 < 0
             , spHdrDist = max 0 (m "header" (spHdrDist d)), spFtrDist = max 0 (m "footer" (spFtrDist d))
             , spCols = columns
             , spColSep = maybe False (readOnOff . Just) (cols >>= ownAttr "sep")
             , spGrid = grid, spPgNum = pgNum, spBreak = brk
             , spTitlePg = fromMaybe False (onOffChild NsW "titlePg" e)
             , spVAlign = valign, spBorders = borders
             , spFootnotePr = fpr, spEndnotePr = epr, spRtl = bidi }
      ns = [ "RTL/complex-script shaping not supported" | bidi ]
        ++ [ "line numbering is not shown" | isJust (child NsW "lnNumType" e) ]
  in (sanitizeSect sp, refs, ns)

------------------------------------------------------------------------------
-- Stories other than the body

-- Run a sub-stream with its own field and numbering state.
subStream :: [NsEvent] -> P a -> P a
subStream evs act = do
  s0 <- get
  put s0 { psEv = evs, psFields = [], psFieldSkip = 0, psNum = emptyNumState }
  r <- act
  modify' $ \s -> s { psEv = psEv s0, psFields = psFields s0, psFieldSkip = psFieldSkip s0, psNum = psNum s0 }
  pure r

partEvents :: Env -> Text -> Maybe [NsEvent]
partEvents env p = fmap nsEventsBytes (pkgRead (evPkg env) p)

storyCtx :: Env -> Story -> Text -> Ctx
storyCtx env st part =
  let (rs, lk) = evRels env part
  in Ctx st part lk rs 0 0 False Nothing

-- A header or footer part.
hdrFtrStory :: Env -> Text -> P (Seq Block)
hdrFtrStory env part = case partEvents env part of
  Nothing -> note "a header or footer could not be read" >> pure Seq.empty
  Just evs -> subStream evs $ do
    m <- peekEv
    case m of
      Just (NsStart _ _ _) -> dropEv >> storyBlocks env (storyCtx env StHdr part)
      _ -> pure Seq.empty

-- The footnotes or endnotes part: each real note's blocks by id.
noteStories :: Env -> Bool -> Text -> P (IM.IntMap (Seq Block))
noteStories env isFoot part = case partEvents env part of
  Nothing -> note "the footnotes or endnotes could not be read" >> pure IM.empty
  Just evs -> subStream evs $ do
    m <- peekEv
    case m of
      Just (NsStart _ _ _) -> do
        dropEv
        childLoop one IM.empty
      _ -> pure IM.empty
  where
    tag = if isFoot then "footnote" else "endnote"
    one acc ev = case ev of
      NsStart q as _
        | q == QName NsW tag -> do
            let typ = lookup (QName NsW "type") as
                mid = lookup (QName NsW "id") as >>= readInt
            case (typ, mid) of
              (t, Just i) | maybe True (== "normal") t, IM.size acc < 65536 -> do
                dropEv
                bs <- storyBlocks env (storyCtx env StNote part)
                modify' $ \s -> s { psFields = [], psFieldSkip = 0 }
                pure (IM.insert i bs acc)
              _ -> dropElem >> pure acc
      _ -> dropElem >> pure acc

------------------------------------------------------------------------------
-- The whole package

parsePackage :: Package -> DocModel
parsePackage pkg = case docxBodyPart pkg of
  Nothing -> emptyDocModel { dmNotes = ["this package has no Word document body"] }
  Just body -> case pkgRead pkg body of
    Nothing -> emptyDocModel { dmNotes = ["the document body could not be read"] }
    Just bytes -> buildModel pkg body bytes

buildModel :: Package -> Text -> BS.ByteString -> DocModel
buildModel pkg body bytes =
  let members = pkgMembers pkg
      -- The names this parse can look up, found by following
      -- relationships from the package and the body (breadth first, at
      -- most 'maxDocParts' parts): every part reached, its relationship
      -- part, every target it names, and the fixed fallbacks. Indexing only
      -- those, and keying the memo tables on the parts reached, keeps the
      -- parse independent of how many members the archive lists (a
      -- 400 000-member archive is one length test per member, in
      -- 'memberIndexFor').
      -- Relationship parts by folded name, for a part whose .rels is
      -- spelt in another case (built on the first miss; only names ending
      -- in .rels are folded, and most parts have no .rels at all).
      relsByFold = M.fromList [ (T.toLower (T.dropWhile (== '/') m), m) | m <- reverse members, isRelsName m ]
      isRelsName m = let e = T.takeEnd 5 m in e == ".rels" || (T.any isAsciiUpper e && T.toLower e == ".rels")
      readPart n = case pkgRead pkg n of
        Just b -> Just b
        Nothing -> M.lookup (T.toLower n) relsByFold >>= pkgRead pkg
      reach = bfs S.empty (Seq.fromList [T.empty, body]) (0 :: Int)
      bfs seen q n = case Seq.viewl q of
        Seq.EmptyL -> []
        prt Seq.:< rest
          | n >= maxDocParts -> []
          | S.member prt seen -> bfs seen rest n
          | otherwise ->
              let rp = relsPartFor prt
                  ts = case readPart rp of
                    Nothing -> []
                    Just b -> [ t | rl <- parseRels b, not (relExternal rl)
                                  , Just t <- [resolveTarget prt (relTarget rl)] ]
                  parts = [ t | t <- ts, ".xml" `T.isSuffixOf` T.toLower t ]
              in (prt, rp, ts) : bfs (S.insert prt seen) (foldl' (Seq.|>) rest parts) (n + 1)
      readable = [ prt | (prt, _, _) <- reach, not (T.null prt) ]
      lookupSet = S.fromList (body : "docProps/core.xml"
                              : concat [ prt : ts | (prt, _, ts) <- reach ])
      idx = memberIndexFor lookupSet members
      relsOfPart p =
        let rs = maybe [] parseRels (readPart (relsPartFor p))
        in (rs, mkRelLookup idx p rs)
      relsMemo = ML.fromList [ (mm, relsOfPart mm) | mm <- T.empty : readable ]
      relsOf p = fromMaybe (relsOfPart p) (ML.lookup p relsMemo)
      treeOf p = do
        bs <- pkgRead pkg p
        (el, cut) <- parseTree bs
        Just (el, snd (relsOf p), cut)
      tree3 = treeOf
      tree p = fmap (\(e, r, _) -> (e, r)) (tree3 p)
      chartMemo = ML.fromList [ (mm, chartPart env mm) | mm <- readable ]
      dspMemo = ML.fromList [ (mm, dspShapes mm) | mm <- readable ]
      dataMemo = ML.fromList [ (mm, dataExt mm) | mm <- readable ]
      -- An estimate from the bytes (elements named @…:sp@), so budgeting
      -- a SmartArt never costs a parse of its drawing.
      dspShapes p = maybe 0 spCount (pkgRead pkg p)
      dataExt p = case pkgRead pkg p >>= \b -> if BS.length b > maxObjectPartBytes then Nothing else parseTree b of
        Just (root, _) -> case [ T.copy r | d <- selfAndDescendants root, elIs NsDsp "dataModelExt" d
                                          , Just r <- [attr NsNone "relId" d] ] of
          (r : _) -> Just r
          [] -> Nothing
        Nothing -> Nothing
      (bodyRels, bodyLookup) = relsOf body
      partOfType t = case [ p | r <- bodyRels, relType r == t, not (relExternal r)
                              , RelPart p _ <- [bodyLookup (relId r)] ] of
        (p : _) -> Just p
        [] -> Nothing
      want t = case partOfType t of
        Nothing -> (Nothing, [])
        Just p -> case tree3 p of
          Just (el, _, cut) -> (Just (p, el), [ "the document's " ++ T.unpack t ++ " part was too large and was cut" | cut ])
          Nothing -> (Nothing, ["the document's " ++ T.unpack t ++ " part could not be read"])
      (setP, n1) = want "settings"
      (themeP, n2) = want "theme"
      (stylesP, n3) = want "styles"
      (numP, n4) = want "numbering"
      (fontP, n5) = want "fontTable"
      si = maybe defaultSettingsInfo (parseSettings . snd) setP
      (mathFontM, mathNotes) = case setP >>= child NsM "mathPr" . snd of
        Just mp -> parseMathPr mp
        Nothing -> (Nothing, [])
      ti = (maybe defaultThemeInfo (parseTheme . snd) themeP)
             { tiLangEA = siLangEA si, tiLangBidi = siLangBidi si }
      th = tiTheme ti
      styles = maybe emptyStyles (parseStyles th . snd) stylesP
      numbering = maybe emptyNumbering (parseNumbering th . snd) numP
      (fonts, embedded) = case fontP of
        Just (p, el) -> parseFontTable (snd (relsOf p)) el
        Nothing -> ([], [])
      corePart = case [ p | r <- fst (relsOf T.empty), relType r == "core-properties", not (relExternal r)
                          , Just p0 <- [resolveTarget T.empty (relTarget r)], Just p <- [lookupMember idx p0] ] of
        (p : _) -> Just p
        [] -> lookupMember idx "docProps/core.xml"
      core = case corePart >>= tree of
        Just (el, _) ->
          let get ns l = maybe T.empty (T.copy . T.strip . textOf) (child ns l el)
          in CoreProps (get NsDc "title") (get NsDc "creator")
        Nothing -> CoreProps T.empty T.empty
      defStyle = fromMaybe T.empty (stDefaultPar styles)
      defRun0 = finalRun ti (stDefRPr styles <> esR (effStyle styles defStyle))
      env = Env
        { evPkg = pkg, evIdx = idx, evTheme = ti, evSet = si, evStyles = styles
        , evNum = numbering, evCore = core
        , evMathFont = fromMaybe (siMathFont si) mathFontM
        , evDefRun = defRun0, evRels = relsOf, evTree = tree, evBody = body
        , evChart = \p -> fromMaybe (chartPart env p) (ML.lookup p chartMemo)
        , evDspShapes = \p -> fromMaybe (dspShapes p) (ML.lookup p dspMemo)
        , evDataExt = \p -> fromMaybe (dataExt p) (ML.lookup p dataMemo) }
      footPart = partOfType "footnotes"
      endPart = partOfType "endnotes"
      run = do
        notes (n1 ++ n2 ++ n3 ++ n4 ++ n5 ++ siNotes si ++ mathNotes)
        when (stCut styles) (note "a style inheritance chain was cut (a cycle or too deep)")
        defRun <- internRun defRun0
        foots <- maybe (pure IM.empty) (noteStories env True) footPart
        ends <- maybe (pure IM.empty) (noteStories env False) endPart
        modify' $ \s -> s { psFootIds = IS.fromList (IM.keys foots), psEndIds = IS.fromList (IM.keys ends) }
        bodyStream env body
        assemble env defRun foots ends fonts embedded
  in evalState run (initPS (nsEventsBytes bytes))

-- Stream the body part.
bodyStream :: Env -> Text -> P ()
bodyStream env body = do
  m <- peekEv
  case m of
    Just (NsStart q _ _) | q == QName NsW "document" -> do
      dropEv
      childLoop docH ()
    _ -> note "the document body is not WordprocessingML" >> dropElem
  modify' $ \s -> s { psFields = [], psFieldSkip = 0 }
  where
    cx = storyCtx env StBody body
    docH () ev = case ev of
      NsStart q _ _
        | q == QName NsW "background" -> do
            me <- takeTree parBudget
            modify' $ \s -> s { psBg = me }
        | q == QName NsW "body" -> dropEv >> childLoop (blockH env cx bodyEmit) ()
        | otherwise -> dropElem
      _ -> dropEv
    bodyEmit () rb = case rb of
      RBPar rp -> do
        p <- resolvePar env noCond Nothing rp
        modify' $ \s -> s { psBody = psBody s Seq.|> BPar p }
        case rpSect rp of
          Just e -> modify' $ \s ->
            let n = Seq.length (psBody s)
            in s { psSecs = psSecs s Seq.|> (psSecStart s, n - psSecStart s, e), psSecStart = n }
          Nothing -> pure ()
      RBTable t -> modify' $ \s -> s { psBody = psBody s Seq.|> BTable t }

assemble :: Env -> RunProps -> IM.IntMap (Seq Block) -> IM.IntMap (Seq Block)
         -> [FontInfo] -> [EmbeddedFont] -> P DocModel
assemble env defRun foots ends fonts embedded = do
  s0 <- get
  -- The last section; an empty one (a final sectPr after the last
  -- paragraph's own) gets a synthesised paragraph, unless the whole
  -- document is empty.
  let n0 = Seq.length (psBody s0)
  when (n0 > 0 && psSecStart s0 >= n0 && not (Seq.null (psSecs s0))) $ do
    o <- lastOrd (storyCtx env StBody T.empty)
    let sid = fromMaybe T.empty (stDefaultPar (evStyles env))
    p <- resolvePar env noCond Nothing (RawPar o sid emptyPPr emptyRPr Nothing [] [] Nothing)
    modify' $ \s -> s { psBody = psBody s Seq.|> BPar p }
  s1 <- get
  let n = Seq.length (psBody s1)
      bodyLk = snd (evRels env (evBody env))
      lastSect = maybe (Element (QName NsW "sectPr") [] emptyScope []) id (psFinalSect s1)
      secsRaw = toList (psSecs s1) ++ [(psSecStart s1, n - psSecStart s1, lastSect)]
  let readS (st, cnt, e) = let (sp, refs, ns) = readSect env bodyLk e in (st, cnt, sp, refs, ns)
      secs1 = map readS secsRaw
  mapM_ (\(_, _, _, _, ns) -> notes ns) secs1
  -- Header and footer parts, each parsed once, ids in order of first use.
  let parts = nubOrd [ p | (_, _, _, refs, _) <- secs1, (_, _, p) <- refs ]
      ids = M.fromList (zip parts [0 ..])
  stories <- forM parts (hdrFtrStory env)
  let hfMap = IM.fromList (zip [0 ..] stories)
      inherit prev refs =
        let pick isH k old = case [ M.lookup p ids | (h, k', p) <- refs, h == isH, k' == k ] of
              (Just i : _) -> Just i
              _ -> old
        in HdrFtrRefs
             { hfHdrDefault = pick True HFDefault (hfHdrDefault prev)
             , hfHdrFirst = pick True HFFirst (hfHdrFirst prev)
             , hfHdrEven = pick True HFEven (hfHdrEven prev)
             , hfFtrDefault = pick False HFDefault (hfFtrDefault prev)
             , hfFtrFirst = pick False HFFirst (hfFtrFirst prev)
             , hfFtrEven = pick False HFEven (hfFtrEven prev) }
      (_, secs2) = foldl' (\(prev, acc) (i, (st, cnt, sp, refs, _)) ->
                              let hf = inherit prev refs
                                  sp' = sp { spHdrFtr = hf, spBreak = if i == (0 :: Int) then SbNextPage else spBreak sp }
                              in (hf, acc Seq.|> (st, cnt, sp')))
                          (noHdrFtr, Seq.empty) (zip [0 ..] secs1)
      si = evSet env
  -- Endnote numbers, in reference order per section.
  s2 <- get
  let (body', secEnds) =
        if psHasEnd s2 then numberEndnotes (siEndPr si) (psBody s2) (toList secs2)
        else (psBody s2, map (const Seq.empty) (toList secs2))
      sections = Seq.fromList [ Section st cnt sp es | ((st, cnt, sp), es) <- zip (toList secs2) secEnds ]
      th = tiTheme (evTheme env)
      bg = if siDisplayBg si
             then psBg s2 >>= readColorAttrs th ("color", "themeColor", "themeTint", "themeShade") >>= unpackColor
             else Nothing
      dm0 = DocModel
        { dmSections = sections, dmBlocks = body', dmHdrFtrs = hfMap
        , dmFootnotes = foots, dmEndnotes = ends
        , dmFootnotePr = siFootPr si, dmEndnotePr = siEndPr si
        , dmTheme = th, dmSettings = siSettings si, dmCore = evCore env
        , dmDefaultRun = defRun, dmEmbedded = embedded, dmFonts = fonts
        , dmBackground = bg, dmParCount = psOrd s2
        , dmNotes = reverse (psNoteRev s2), dmEstBytes = 0 }
  pure dm0 { dmEstBytes = estBytes dm0 }

nubOrd :: Ord a => [a] -> [a]
nubOrd = go S.empty
  where
    go _ [] = []
    go seen (x : xs) | S.member x seen = go seen xs
                     | otherwise = x : go (S.insert x seen) xs

-- Number the endnote references section by section and list each
-- section's endnotes.
numberEndnotes :: NoteProps -> Seq Block -> [(Int, Int, SectProps)] -> (Seq Block, [Seq SectEndnote])
numberEndnotes docPr blocks secs =
  let step (c0, acc, outs) (st, cnt, sp) =
        let np = fromMaybe docPr (spEndnotePr sp)
            c1 = if npRestart np == NrEachSect then npStart np - 1 else c0
            range = Seq.take cnt (Seq.drop st blocks)
            (range', (c2, _, list)) = runState (traverse patchBlock range) (c1, IM.empty, Seq.empty)
        in (c2, acc <> range', outs ++ [list])
      (_, out, lists) = foldl' step (npStart docPr - 1, Seq.empty, []) secs
  in (out, lists)
  where
    patchBlock b = case b of
      BPar p -> do
        inls <- traverse patchInl (parInlines p)
        pure (BPar p { parInlines = inls })
      BTable t -> do
        rows <- traverse (\r -> do
                  cs <- traverse (\c -> do
                          bs <- traverse patchBlock (cellBlocks c)
                          pure c { cellBlocks = bs }) (rowCells r)
                  pure r { rowCells = cs }) (tblRows t)
        pure (BTable t { tblRows = rows })
    patchInl i = case i of
      IEndnoteRef rp nid _ mark -> do
        (c, seen, list) <- get
        case IM.lookup nid seen of
          Just k -> pure (IEndnoteRef rp nid k mark)
          Nothing -> do
            let k = if isJust mark then 0 else c + 1
                c' = if isJust mark then c else c + 1
            put (c', IM.insert nid k seen, list Seq.|> SectEndnote nid k)
            pure (IEndnoteRef rp nid k mark)
      _ -> pure i

-- The parser's estimate of the model's live heap.
data Est = Est !Int !Int !Int

estBytes :: DocModel -> Int
estBytes dm =
  let Est runs chars objs = foldDoc (Visit { vRun = \(Est r c o) _ t -> Est (r + 1) (c + T.length t) o
                                           , vObj = \(Est r c o) _ -> Est r c (o + 1) }) (Est 0 0 0) dm
      blocks = length (bodyParOrds dm) + IM.size (dmHdrFtrs dm) + IM.size (dmFootnotes dm) + IM.size (dmEndnotes dm)
  in 16384 + 96 * runs + 2 * chars + 1024 * objs + 256 * blocks

------------------------------------------------------------------------------
-- The canonical paragraph ordinal

-- | The subtrees of the body whose @\<w:p\>@ elements have no canonical
-- ordinal (plan §4.3): exactly the ones "Cmedit.Docx" skips when it maps
-- the body for the reflow view, so the two views count the same
-- paragraphs. Drawings, VML pictures and embedded objects (whose
-- paragraphs are text-box content), @w:txbxContent@ itself, an
-- @mc:Fallback@ (a duplicate of the choice beside it), tracked deletions
-- and moves, and the property subtrees.
canonicalSkipped :: QName -> Bool
canonicalSkipped (QName ns l) = case ns of
  NsMc -> l == "Fallback"
  NsW -> l `elem` [ "drawing", "pict", "object", "txbxContent", "del", "moveFrom", "sectPr"
                  , "background", "sdtPr", "sdtEndPr", "rPrChange", "pPrChange", "framePr" ]
  _ -> False

-- | The number of canonical ordinals a body part issues: the count of
-- @\<w:p\>@ elements inside @\<w:body\>@, in document order, table cells
-- included, outside every 'canonicalSkipped' subtree. The @k@-th such
-- element (from 0) has ordinal @k@.
--
-- This is the executable form of plan §4.3's definition, over the raw
-- event stream ("Cmedit.XmlNs".'Cmedit.XmlNs.nsEvents', where alternate
-- content is not yet resolved): a paragraph inside an @mc:Choice@ counts
-- /whether or not that choice is the branch the parser selects/, and one
-- inside an @mc:Fallback@ never does. So when the parser selects a
-- fallback at body level, its paragraphs take no ordinals of their own
-- (they repeat the ordinal before them) and the counter still advances
-- past the paragraphs of the choices it did not take. The parser's
-- 'dmParCount' equals this function on the same part, and
-- @Cmedit.Docx.docxParsIndexed@ records the same ordinals.
canonicalParCount :: [NsEvent] -> Int
canonicalParCount = go False (0 :: Int) (0 :: Int) (0 :: Int)
  where
    -- in body?, depth inside the body, depth at which a skipped subtree
    -- began (0 = not skipping), count so far
    go _ _ _ !n [] = n
    go inBody !d !skip !n (ev : rest) = case ev of
      NsText _ -> go inBody d skip n rest
      NsStart q _ _
        | not inBody -> go (q == QName NsW "body") 0 0 n rest
        | skip > 0 -> go inBody (d + 1) skip n rest
        | canonicalSkipped q -> go inBody (d + 1) (d + 1) n rest
        | q == QName NsW "p" -> go inBody (d + 1) skip (n + 1) rest
        | otherwise -> go inBody (d + 1) skip n rest
      NsEnd
        | not inBody -> go inBody d skip n rest
        | d == 0 -> n
        | skip > 0 && d == skip -> go inBody (d - 1) 0 n rest
        | otherwise -> go inBody (d - 1) skip n rest
