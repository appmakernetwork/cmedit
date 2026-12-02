{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# OPTIONS_GHC -fno-omit-yields #-}
{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE OverloadedStrings #-}
-- | Namespace-resolved XML for the OOXML parsers of the graphical page view
-- (plan 0043 §4.2): names by namespace /URI/, a bounded element tree, the
-- query and unit helpers every parser shares, and the
-- @mc:AlternateContent@ rule.
--
-- __Frozen contract__ (@docs\/plans\/completed\/0043-contracts.md@). It is
-- the type the parse-side hand-off is written in: workstream A walks a part
-- and hands an 'Element' to the object workstreams' parsers
-- (@Cmedit.DocxDraw.parseDrawing@, @Cmedit.Chart.parseChart@,
-- @Cmedit.MathLayout.parseMath@).
--
-- __Why not "Cmedit.Xml"'s local names.__ Across OOXML the local names
-- collide: @w:p@ and @a:p@, @w:r@ \/ @a:r@ \/ @m:r@, @w:tbl@ and @a:tbl@,
-- @r:id@ and @w:id@. And the /prefixes/ are not fixed either: a producer may
-- bind @ns0@ to the WordprocessingML namespace, or make it the default. The
-- only stable identity is the URI, so this module resolves every name
-- through the @xmlns@ declarations in scope to a compact 'Ns', mapping both
-- of ECMA-376's URI families (Transitional
-- @http:\/\/schemas.openxmlformats.org\/...@ and Strict
-- @http:\/\/purl.oclc.org\/ooxml\/...@) to the same constructor.
--
-- __Two levels, on purpose.__
--
-- * 'nsEvents' is a /lazy/, well-nested stream of resolved events. A
--   consumer that stops (a block cap, a character budget) stops the
--   tokeniser too, exactly as with "Cmedit.Xml".
-- * 'takeElement' builds a /strict/ 'Element' for one subtree of that
--   stream and returns the rest of it. The body parser streams
--   @word\/document.xml@ and takes one paragraph or table at a time, so a
--   16 MiB part never exists as one tree; 'parseTree' takes a whole small
--   part (styles, theme, a chart) in one go.
--
-- A strict subtree is the right shape for what consumes it: property
-- lookups go back and forth over an element's children, which a stream
-- cannot do. Its size is bounded by the node budget its caller passes
-- ('maxTreeNodes' for a whole part: about 100 bytes a node with names
-- interned, so on the order of 100 MiB for the worst part
-- 'Cmedit.Zip.maxMemberBytes' admits, and a few MiB for a real one).
--
-- __Never an exception, always a bound__: any input, truncated or hostile,
-- yields a well-nested stream; depth is at most 'maxNsDepth', bindings in
-- scope at most 'maxNsBindings', attributes per element at most
-- 'maxNsAttrs', a tree at most its node budget.
--
-- __@mc:AlternateContent@ is resolved when a tree is built__, not by each
-- parser: 'takeElement' replaces every alternate-content element with the
-- one branch 'selectAlternate' picks, so an 'Element' never contains one
-- and 'child', 'children' and 'textOf' can never see both a shape and its
-- fallback. Every
-- retained 'Text' is detached from the input (names are interned, values
-- copied), so a tree never pins the decoded part.
--
-- Imports "Cmedit.Xml" and, for the unit helpers, "Cmedit.DocModel".
module Cmedit.XmlNs
  ( -- * Namespaces
    Ns(..)
  , uriNs
  , QName(..)
  , Scope
  , emptyScope
  , resolvePrefix
  , scopeBindings
    -- * The resolved event stream
  , NsEvent(..)
  , nsEvents
  , nsEventsBytes
    -- * Trees
  , Element(..)
  , Node(..)
  , takeElement
  , skipElement
  , parseTree
  , parseTreeText
  , maxTreeNodes
  , maxNsDepth
  , maxNsBindings
  , maxNsAttrs
    -- * Queries
  , elIs
  , elNs
  , elLocal
  , childElems
  , child
  , children
  , descend
  , attr
  , ownAttr
  , valOf
  , childVal
  , textOf
    -- * Attribute values
  , readInt
  , readDouble
  , readOnOff
  , onOffChild
  , readHexColor
    -- * Lengths
  , readTwips
  , readHalfPts
  , readEighthPts
  , readEmu
  , readUniversal
  , readPct100k
  , readPct50
    -- * Markup compatibility
  , defaultSupportedNs
  , selectAlternate
    -- * Relationships
  , RelTarget(..)
  , RelLookup
  , noRels
  ) where

import qualified Data.ByteString as BS
import Data.Char (digitToInt, isAlpha, isDigit, isHexDigit, isSpace)
import Data.List (foldl')
import qualified Data.Map.Strict as M
import Data.Text (Text)
import qualified Data.Text as T

import Cmedit.DocModel
  ( Twip64, emuToTwip64, eighthPtsT, halfPtsT, ptToTwip64, twipsT )
import Cmedit.Scene (Color(..))
import Cmedit.Xml (XmlEvent(..), decodeXmlBytes, parseXmlQualified)

------------------------------------------------------------------------------
-- Namespaces

-- | The namespaces the OOXML parsers tell apart. Both the Transitional and
-- the Strict URI of a vocabulary map to one constructor.
data Ns
  = NsW        -- ^ WordprocessingML main (@w:@).
  | NsA        -- ^ DrawingML main (@a:@).
  | NsWp       -- ^ DrawingML word-processing drawing (@wp:@: @inline@, @anchor@).
  | NsPic      -- ^ DrawingML picture (@pic:@).
  | NsLc       -- ^ DrawingML locked canvas (@lc:lockedCanvas@: a drawing pasted from PowerPoint or Excel).
  | NsWps      -- ^ Word 2010 shapes (@wps:@).
  | NsWpg      -- ^ Word 2010 groups (@wpg:@).
  | NsWpc      -- ^ Word 2010 drawing canvas (@wpc:@).
  | NsC        -- ^ DrawingML charts (@c:@).
  | NsDgm      -- ^ DrawingML diagrams (@dgm:@).
  | NsDsp      -- ^ SmartArt's cached drawing (@dsp:@).
  | NsM        -- ^ Office math (@m:@).
  | NsR        -- ^ Document relationships (@r:id@, @r:embed@).
  | NsMc       -- ^ Markup compatibility (@mc:AlternateContent@).
  | NsV        -- ^ VML (@v:@).
  | NsO        -- ^ VML office extensions (@o:@).
  | NsW10      -- ^ VML Word extensions (@w10:wrap@).
  | NsAsvg     -- ^ The SVG blip extension (@asvg:svgBlip@).
  | NsW14      -- ^ Word 2010 main extensions (@w14:@).
  | NsWp14     -- ^ Word 2010 drawing extensions (@wp14:@).
  | NsRel      -- ^ Package relationships (@_rels\/*.rels@).
  | NsCt       -- ^ Package content types.
  | NsCp       -- ^ Core properties (@cp:@).
  | NsDc       -- ^ Dublin Core elements (@dc:title@, @dc:creator@).
  | NsDcTerms  -- ^ Dublin Core terms.
  | NsEp       -- ^ Extended properties (@docProps\/app.xml@: @Pages@).
  | NsXml      -- ^ The @xml:@ prefix (@xml:space@), always bound.
  | NsNone     -- ^ No namespace: an unprefixed attribute, or an unprefixed element with no default namespace in scope.
  | NsOther    -- ^ A namespace this module does not name, or a prefix nothing declared.
  deriving (Eq, Ord, Show, Enum, Bounded)

-- | The namespace of a URI (as written in an @xmlns@ declaration;
-- surrounding space is ignored). 'NsNone' for the empty URI (which is how
-- @xmlns=""@ un-declares a default), 'NsOther' for one not listed.
uriNs :: Text -> Ns
uriNs u0
  | T.null u = NsNone
  | otherwise = M.findWithDefault NsOther u uriTable
  where u = T.strip u0

uriTable :: M.Map Text Ns
uriTable = M.fromList
  [ (ox "wordprocessingml/2006/main", NsW), (st "wordprocessingml/main", NsW)
  , (ox "drawingml/2006/main", NsA), (st "drawingml/main", NsA)
  , (ox "drawingml/2006/wordprocessingDrawing", NsWp), (st "drawingml/wordprocessingDrawing", NsWp)
  , (ox "drawingml/2006/picture", NsPic), (st "drawingml/picture", NsPic)
  , (ox "drawingml/2006/lockedCanvas", NsLc), (st "drawingml/lockedCanvas", NsLc)
  , (ox "drawingml/2006/chart", NsC), (st "drawingml/chart", NsC)
  , (ox "drawingml/2006/diagram", NsDgm), (st "drawingml/diagram", NsDgm)
  , (ox "officeDocument/2006/math", NsM), (st "officeDocument/math", NsM)
  , (ox "officeDocument/2006/relationships", NsR), (st "officeDocument/relationships", NsR)
  , (ox "officeDocument/2006/extended-properties", NsEp), (st "officeDocument/extendedProperties", NsEp)
  , (ox "markup-compatibility/2006", NsMc)
  , (ox "package/2006/relationships", NsRel)
  , (ox "package/2006/content-types", NsCt)
  , (ox "package/2006/metadata/core-properties", NsCp)
  , (ms "word/2010/wordprocessingShape", NsWps)
  , (ms "word/2010/wordprocessingGroup", NsWpg)
  , (ms "word/2010/wordprocessingCanvas", NsWpc)
  , (ms "word/2010/wordml", NsW14)
  , (ms "word/2010/wordprocessingDrawing", NsWp14)
  , (ms "drawing/2008/diagram", NsDsp)
  , (ms "drawing/2016/SVG/main", NsAsvg)
  , ("urn:schemas-microsoft-com:vml", NsV)
  , ("urn:schemas-microsoft-com:office:office", NsO)
  , ("urn:schemas-microsoft-com:office:word", NsW10)
  , ("http://purl.org/dc/elements/1.1/", NsDc)
  , ("http://purl.org/dc/terms/", NsDcTerms)
  , ("http://www.w3.org/XML/1998/namespace", NsXml)
  ]
  where
    ox, st, ms :: Text -> Text
    ox = T.append "http://schemas.openxmlformats.org/"
    st = T.append "http://purl.oclc.org/ooxml/"
    ms = T.append "http://schemas.microsoft.com/office/"

-- | A resolved name: namespace and local part. The local part is detached
-- from the input (and shared between equal names of one parse).
data QName = QName !Ns !Text
  deriving (Eq, Ord, Show)

-- | The prefix bindings in scope at an element, innermost first; the empty
-- prefix is the default namespace. Shared structurally between an element
-- and its children when they declare nothing, so carrying it costs a
-- pointer. At most 'maxNsBindings' bindings.
data Scope = Scope !Int ![(Text, Ns)]
  deriving (Eq, Show)

-- | Nothing declared.
emptyScope :: Scope
emptyScope = Scope 0 []

-- | The bindings, innermost first (a prefix may appear more than once; the
-- first wins).
scopeBindings :: Scope -> [(Text, Ns)]
scopeBindings (Scope _ bs) = bs

-- | The namespace a prefix is bound to in a scope: 'NsXml' for @xml@,
-- 'NsOther' for a prefix nothing declared. This is what resolves the
-- prefixes inside attribute /values/ (@mc:Choice Requires="wps w14"@).
-- The empty prefix gives the default namespace ('NsNone' when there is
-- none).
resolvePrefix :: Scope -> Text -> Ns
resolvePrefix (Scope _ bs) p
  | p == "xml" = NsXml
  | otherwise = case lookup p bs of
      Just ns -> ns
      Nothing -> if T.null p then NsNone else NsOther

-- | Bindings one scope may hold. Declarations past it are ignored, which
-- bounds the cost of resolving a name (a scan of the scope) whatever a
-- hostile part declares: a prefix first declared past the cap resolves to
-- 'NsOther', and one /re/-declared past it keeps its outer binding. Real
-- parts declare about thirty, nearly all on the root.
maxNsBindings :: Int
maxNsBindings = 64

-- | Attributes kept per element (namespace declarations aside); the rest
-- are dropped. OOXML elements carry a handful; without the cap one element
-- with a few hundred thousand attributes would be kept whole, outside any
-- node budget.
maxNsAttrs :: Int
maxNsAttrs = 256

-- | Deepest element nesting in the event stream and in a tree. Equal to
-- 'Cmedit.Xml.maxXmlDepth', at which the tokeniser /ends its stream/: a
-- part nested deeper than this loses everything after that point, not just
-- the deep subtree (the open elements are closed, so the stream still
-- nests).
maxNsDepth :: Int
maxNsDepth = 256

------------------------------------------------------------------------------
-- The resolved event stream

-- | One event of the resolved stream.
data NsEvent
  = NsStart !QName ![(QName, Text)] !Scope
      -- ^ An element opens: its name, its attributes in document order
      -- (namespace declarations removed, values detached), and the scope in
      -- force inside it.
  | NsEnd
      -- ^ The innermost open element closes.
  | NsText !Text
      -- ^ Character data inside an element (detached; entity references
      -- resolved by the tokeniser).
  deriving (Eq, Show)

-- | The resolved, lazy event stream of a document.
--
-- Guarantees, for /any/ input:
--
-- * __Well nested.__ Every 'NsStart' has its 'NsEnd': a stray closing tag
--   is dropped, and elements still open when the input (or the tokeniser's
--   depth limit) ends are closed. A consumer may keep a plain depth
--   counter.
-- * Nesting never exceeds 'maxNsDepth'.
-- * There is no text outside the root element, and nothing after the
--   root's 'NsEnd' is promised to be meaningful (a second root is passed
--   through as written; 'parseTree' reads only the first).
-- * An element name with a prefix nothing declared is in 'NsOther'; an
--   unprefixed element takes the default namespace; an __unprefixed
--   attribute is in no namespace__ ('NsNone'), as XML says, whatever its
--   element's namespace is.
nsEvents :: Text -> [NsEvent]
nsEvents = go M.empty 0 [] . parseXmlQualified
  where
    -- intern table, scopes of the open elements (innermost first), events
    go :: M.Map Text Text -> Int -> [Scope] -> [XmlEvent] -> [NsEvent]
    go _ _ stack [] = map (const NsEnd) stack
    go !tbl !depth stack (ev : rest) = case ev of
      XText t
        | null stack -> go tbl depth stack rest
        | otherwise -> NsText (T.copy t) : go tbl depth stack rest
      XEnd _ -> case stack of
        [] -> go tbl depth stack rest
        (_ : up) -> NsEnd : go tbl (depth - 1) up rest
      XStart nm as
        | depth >= maxNsDepth -> map (const NsEnd) stack
        | otherwise ->
            let outer = case stack of
                  (s : _) -> s
                  [] -> emptyScope
                scope = foldl' declare outer as
                (tbl1, qn) = resolveName True scope tbl nm
                (tbl2, _, ras) = foldl' (attrStep scope) (tbl1, 0 :: Int, []) as
            in NsStart qn (reverse ras) scope : go tbl2 (depth + 1) (scope : stack) rest

    declare sc@(Scope n bs) (k, v)
      | n >= maxNsBindings = sc
      | k == "xmlns" = let !ns = uriNs v in Scope (n + 1) ((T.empty, ns) : bs)
      | Just p <- T.stripPrefix "xmlns:" k, not (T.null p) =
          let !p' = T.copy p
              !ns = uriNs v
          in Scope (n + 1) ((p', ns) : bs)
      | otherwise = sc

    -- Both halves of a kept attribute are forced before it is consed: a
    -- lazy @T.copy v@ would be a thunk holding the decoded part.
    attrStep scope (!tbl, !n, acc) (k, v)
      | k == "xmlns" || "xmlns:" `T.isPrefixOf` k = (tbl, n, acc)
      | n >= maxNsAttrs = (tbl, n, acc)
      | otherwise =
          let (!tbl', !qn) = resolveName False scope tbl k
              !v' = T.copy v
          in (tbl', n + 1, (qn, v') : acc)

    -- An element takes the default namespace when unprefixed; an attribute
    -- takes none.
    resolveName isElem scope tbl nm =
      let (p, l) = case T.breakOn ":" nm of
            (a, b) | T.null b -> (T.empty, a)
                   | otherwise -> (a, T.drop 1 b)
          ns | T.null p = if isElem then resolvePrefix scope T.empty else NsNone
             | otherwise = resolvePrefix scope p
          (!tbl', !l') = intern tbl l
          !qn = QName ns l'
      in (tbl', qn)

    intern tbl l = case M.lookup l tbl of
      Just shared -> (tbl, shared)
      Nothing
        | M.size tbl >= maxInterned -> (tbl, T.copy l)
        | otherwise -> let c = T.copy l in (M.insert c c tbl, c)

-- Distinct local names shared per parse (OOXML has a few hundred).
maxInterned :: Int
maxInterned = 4096

-- | 'nsEvents' of a part's bytes (BOM-sniffed, lenient UTF-8).
nsEventsBytes :: BS.ByteString -> [NsEvent]
nsEventsBytes = nsEvents . decodeXmlBytes

------------------------------------------------------------------------------
-- Trees

-- | An element with everything under it, strict.
data Element = Element
  { elName  :: !QName
  , elAttrs :: ![(QName, Text)]   -- ^ In document order, namespace declarations removed.
  , elScope :: !Scope             -- ^ The prefix bindings in force at this element.
  , elKids  :: ![Node]
      -- ^ In document order. In an element that has element children,
      -- whitespace-only text between them is dropped (it is indentation);
      -- an element with only text keeps it exactly, so @\<w:t\> \<\/w:t\>@ is
      -- a space.
  } deriving (Eq, Show)

data Node
  = NElem !Element
  | NText !Text
  deriving (Eq, Show)

-- | Nodes (elements and text nodes) in a tree taken with 'parseTree'.
maxTreeNodes :: Int
maxTreeNodes = 1000000

-- | Take the element that begins at the head of a stream, with a budget of
-- nodes, and return the events after its end. 'Nothing' when the stream
-- does not begin with an 'NsStart'.
--
-- The predicate says which namespaces the caller's parsers read
-- ('defaultSupportedNs'). Every @mc:AlternateContent@ under the element is
-- replaced, in place, by the children of the branch 'selectAlternate'
-- picks with it (resolved in the scope of its own @mc:Choice@), nested ones
-- included, so the result contains none. If the element taken is itself an
-- alternate content, it is returned with the selected branch as its
-- children. Every element and text node costs one node of the budget and
-- every attribute one more, whether or not its branch is the one kept.
--
-- The 'Bool' says the tree was cut: nodes past the budget (and whole
-- subtrees that would begin past it) are dropped, but the stream is still
-- consumed to the element's own end, so the caller stays in step. The
-- caller reports the cut in its notes.
takeElement :: (Ns -> Bool) -> Int -> [NsEvent] -> Maybe (Element, Bool, [NsEvent])
takeElement supported budget (NsStart q as sc : rest) =
  Just (build [Frame q as sc []] 1 (1 + length as) False 0 rest)
  where
    -- open frames (innermost first), their number, nodes used, cut?, depth inside a
    -- dropped subtree, events
    build :: [Frame] -> Int -> Int -> Bool -> Int -> [NsEvent] -> (Element, Bool, [NsEvent])
    build frames !depth !n !cut !skip evs = case evs of
      [] -> (closeAll frames, cut, [])
      NsText t : r
        | skip > 0 -> build frames depth n cut skip r
        | n >= budget -> build frames depth n True skip r
        | otherwise -> build (push (NText t) frames) depth (n + 1) cut skip r
      NsStart q' as' sc' : r
        | skip > 0 -> build frames depth n cut (skip + 1) r
        | n >= budget || depth >= maxNsDepth -> build frames depth n True 1 r
        | otherwise -> build (Frame q' as' sc' [] : frames) (depth + 1) (n + 1 + length as') cut skip r
      NsEnd : r
        | skip > 0 -> build frames depth n cut (skip - 1) r
        | otherwise -> case frames of
            [f] -> (rootOf (finish f), cut, r)
            (f : up) -> build (close (finish f) up) (depth - 1) n cut skip r
            [] -> (Element q as sc [], cut, r)
    push node (Frame fq fa fs kids : up) = Frame fq fa fs (node : kids) : up
    push _ [] = []
    -- A finished child joins its parent: an alternate content as the nodes
    -- of its selected branch, anything else as itself.
    close el up
      | isAlternate el = foldl' (flip push) up (selectAlternate supported el)
      | otherwise = push (NElem el) up
    rootOf el
      | isAlternate el = el { elKids = selectAlternate supported el }
      | otherwise = el
    isAlternate el = elName el == QName NsMc "AlternateContent"
    closeAll frames = case frames of
      [f] -> rootOf (finish f)
      (f : up) -> closeAll (close (finish f) up)
      [] -> Element q as sc []
takeElement _ _ _ = Nothing

data Frame = Frame !QName ![(QName, Text)] !Scope ![Node]

finish :: Frame -> Element
finish (Frame q as sc revKids) =
  let kids = reverse revKids
      hasElem = any isElem kids
      keep k = case k of
        NText t -> not (T.all isSpace t)
        NElem _ -> True
  in Element q as sc (if hasElem then filter keep kids else kids)
  where isElem k = case k of
          NElem _ -> True
          NText _ -> False

-- | Drop the element that begins at the head of a stream without building
-- it; the stream unchanged when it does not begin with an 'NsStart'.
skipElement :: [NsEvent] -> [NsEvent]
skipElement (NsStart _ _ _ : rest) = go (1 :: Int) rest
  where
    go 0 evs = evs
    go _ [] = []
    go !d (e : r) = case e of
      NsStart _ _ _ -> go (d + 1) r
      NsEnd -> go (d - 1) r
      NsText _ -> go d r
skipElement evs = evs

-- | The root element of a whole part, under 'maxTreeNodes' and with
-- 'defaultSupportedNs' deciding alternate content, and whether the tree was
-- cut. 'Nothing' when the bytes hold no element at all.
parseTree :: BS.ByteString -> Maybe (Element, Bool)
parseTree = parseTreeText . decodeXmlBytes

-- | 'parseTree' for decoded text.
parseTreeText :: Text -> Maybe (Element, Bool)
parseTreeText t = case takeElement defaultSupportedNs maxTreeNodes (nsEvents t) of
  Just (e, cut, _) -> Just (e, cut)
  Nothing -> Nothing

------------------------------------------------------------------------------
-- Queries

elNs :: Element -> Ns
elNs e = let QName ns _ = elName e in ns

elLocal :: Element -> Text
elLocal e = let QName _ l = elName e in l

-- | Is the element this name?
elIs :: Ns -> Text -> Element -> Bool
elIs ns l e = elName e == QName ns l

-- | The element children, in order.
childElems :: Element -> [Element]
childElems e = [ c | NElem c <- elKids e ]

-- | The first child with a name.
child :: Ns -> Text -> Element -> Maybe Element
child ns l e = case children ns l e of
  (c : _) -> Just c
  [] -> Nothing

-- | Every child with a name, in order.
children :: Ns -> Text -> Element -> [Element]
children ns l e = [ c | c <- childElems e, elIs ns l c ]

-- | Follow a path of child names from an element (@descend [(NsW, "pPr"),
-- (NsW, "jc")]@), taking the first match at each step.
descend :: [(Ns, Text)] -> Element -> Maybe Element
descend path e = foldl' (\m (ns, l) -> m >>= child ns l) (Just e) path

-- | An attribute by namespace and local name.
attr :: Ns -> Text -> Element -> Maybe Text
attr ns l e = lookup (QName ns l) (elAttrs e)

-- | An attribute \"of the element's own vocabulary\": in the element's
-- namespace (@w:val@ on a @w:@ element, as WordprocessingML writes it) or,
-- failing that, in none (@val@, as DrawingML, charts and some producers
-- write it). The accessor to use for everything except attributes that
-- belong to a /different/ vocabulary (@r:id@, @xml:space@), which take
-- 'attr'.
ownAttr :: Text -> Element -> Maybe Text
ownAttr l e = case attr (elNs e) l e of
  Just v -> Just v
  Nothing -> attr NsNone l e

-- | The element's @val@ attribute ('ownAttr').
valOf :: Element -> Maybe Text
valOf = ownAttr "val"

-- | The @val@ of the first child with a name: @childVal NsW "jc" pPr@.
childVal :: Ns -> Text -> Element -> Maybe Text
childVal ns l e = child ns l e >>= valOf

-- | All the character data under an element, in document order.
textOf :: Element -> Text
textOf e = T.concat (go e [])
  where
    go el acc = foldr step acc (elKids el)
    step k acc = case k of
      NText t -> t : acc
      NElem c -> go c acc

------------------------------------------------------------------------------
-- Attribute values

-- | A decimal integer with an optional sign, surrounding space ignored.
-- Saturates at ±10^18 instead of overflowing (the unit helpers of
-- "Cmedit.DocModel" clamp from there). 'Nothing' for anything else.
readInt :: Text -> Maybe Int
readInt t0 =
  let t = T.strip t0
      (neg, ds) = case T.uncons t of
        Just ('-', r) -> (True, r)
        Just ('+', r) -> (False, r)
        _ -> (False, t)
  in if T.null ds || not (T.all isDigit ds) then Nothing
     else let v = T.foldl' (\a c -> if a > (lim - 9) `div` 10 then lim else a * 10 + digitToInt c) 0 ds
          in Just (if neg then negate (min lim v) else min lim v)
  where lim = 1000000000000000000 :: Int

-- | A decimal number (@-12.5@, @.5@, @1e-3@), surrounding space ignored.
-- 'Nothing' for anything else, and for a value that is not finite: a
-- 'Just' is never NaN or infinite.
readDouble :: Text -> Maybe Double
readDouble t0 =
  let t = T.strip t0
      (neg, r0) = case T.uncons t of
        Just ('-', r) -> (True, r)
        Just ('+', r) -> (False, r)
        _ -> (False, t)
      (ip, r1) = T.span isDigit r0
      (fp, r2) = case T.uncons r1 of
        Just ('.', r) -> T.span isDigit r
        _ -> (T.empty, r1)
      expo = case T.uncons r2 of
        Nothing -> Just 0
        Just (c, r) | c == 'e' || c == 'E' -> fmap (max (-400) . min 400) (readInt r)
        _ -> Nothing
      digits = T.take 40 ip
      dropped = T.length ip - T.length digits
      frac = T.take 40 fp
      mant = T.foldl' (\a c -> a * 10 + fromIntegral (digitToInt c)) (0 :: Double) (digits <> frac)
  in if T.null ip && T.null fp then Nothing
     else case expo of
       Nothing -> Nothing
       Just ex ->
         let v = mant * (10 ^^ (ex + min 400 dropped - T.length frac))
             v' = if neg then negate v else v
         in if isNaN v' || isInfinite v' then Nothing else Just v'

-- | @ST_OnOff@ for a toggle /element/'s @val@: absent means on (@\<w:b\/\>@),
-- and @0@, @false@ and @off@ mean off.
readOnOff :: Maybe Text -> Bool
readOnOff mv = case fmap (T.toLower . T.strip) mv of
  Nothing -> True
  Just v -> not (v == "0" || v == "false" || v == "off")

-- | A toggle child of a property element: 'Nothing' when the child is
-- absent (inherit), otherwise what it says.
onOffChild :: Ns -> Text -> Element -> Maybe Bool
onOffChild ns l e = fmap (readOnOff . valOf) (child ns l e)

-- | A six-digit hexadecimal colour (@FF8000@, with or without a leading
-- @#@), opaque. 'Nothing' for @auto@ and anything else.
readHexColor :: Text -> Maybe Color
readHexColor t0 =
  let t = T.strip t0
      h = maybe t id (T.stripPrefix "#" t)
  in if T.length h == 6 && T.all isHexDigit h
       then Just (Color (byte 0) (byte 2) (byte 4) 1)
       else Nothing
  where
    t1 = T.strip t0
    hex = maybe t1 id (T.stripPrefix "#" t1)
    byte i = fromIntegral (T.foldl' (\a c -> a * 16 + digitToInt c) (0 :: Int) (T.take 2 (T.drop i hex))) / 255

------------------------------------------------------------------------------
-- Lengths

-- | A number followed by a unit (@12pt@, @1.5in@, @2.54cm@, @10mm@, @1pc@,
-- @1pi@, @16px@), as layout units: ECMA-376's universal measure, and VML's
-- CSS lengths. 'Nothing' without a recognised unit.
readUniversal :: Text -> Maybe Twip64
readUniversal t0 =
  let t = T.strip t0
      unit = T.takeWhileEnd isAlpha t
      num = T.dropEnd (T.length unit) t
  in do
    v <- readDouble num
    k <- case T.toLower (T.strip unit) of
      "pt" -> Just 1
      "in" -> Just 72
      "cm" -> Just (72 / 2.54)
      "mm" -> Just (72 / 25.4)
      "pc" -> Just 12
      "pi" -> Just 12
      "px" -> Just 0.75
      _ -> Nothing
    Just (ptToTwip64 (v * k))

-- Either a bare number in a unit of @per@ points each, or a universal
-- measure.
measure :: (Int -> Twip64) -> Double -> Text -> Maybe Twip64
measure whole perPt t = case readInt t of
  Just n -> Just (whole n)
  Nothing -> case readUniversal t of
    Just u -> Just u
    Nothing -> fmap (\d -> ptToTwip64 (d * perPt)) (readDouble t)

-- | A twips measure (@w:ind@, @w:spacing@, @w:pgSz@, @dxa@ widths): a
-- whole number of twentieths of a point, or a universal measure.
readTwips :: Text -> Maybe Twip64
readTwips = measure twipsT (1 / 20)

-- | A half-point measure (@w:sz@, @w:position@, @w:kern@).
readHalfPts :: Text -> Maybe Twip64
readHalfPts = measure halfPtsT (1 / 2)

-- | An eighth-point measure (a border's @w:sz@).
readEighthPts :: Text -> Maybe Twip64
readEighthPts = measure eighthPtsT (1 / 8)

-- | A DrawingML coordinate: a whole number of EMU (through
-- 'emuToTwip64', the one EMU rounding), or a universal measure.
readEmu :: Text -> Maybe Twip64
readEmu t = case readInt t of
  Just n -> Just (emuToTwip64 n)
  Nothing -> readUniversal t

-- | A DrawingML percentage in thousandths of a percent: @50000@
-- (Transitional) or @50%@ (Strict), both 50000. For
-- 'Cmedit.DocModel.pct100kOf'.
readPct100k :: Text -> Maybe Int
readPct100k t0 =
  let t = T.strip t0
  in case T.stripSuffix "%" t of
       Just p -> fmap (\d -> round (max (-1.0e9) (min 1.0e9 (d * 1000)))) (readDouble p)
       Nothing -> readInt t

-- | A table width's percentage in fiftieths of a percent: @2500@
-- (Transitional @w:w@ with @w:type="pct"@) or @50%@ (Strict), both 2500.
-- For 'Cmedit.DocModel.pct50Of'.
readPct50 :: Text -> Maybe Int
readPct50 t0 =
  let t = T.strip t0
  in case T.stripSuffix "%" t of
       Just p -> fmap (\d -> round (max (-1.0e9) (min 1.0e9 (d * 50)))) (readDouble p)
       Nothing -> readInt t

------------------------------------------------------------------------------
-- Markup compatibility

-- | The namespaces whose content the page view's parsers read, for
-- 'takeElement' and 'selectAlternate': everything this module names except
-- the drawing canvas ('NsWpc', whose VML fallback is what gets drawn) and
-- the Word 2010 drawing extensions ('NsWp14': a @Choice@ requiring them
-- positions a float by percentage, which the model cannot express, and its
-- @Fallback@ carries the same float with a plain offset), and neither
-- 'NsOther' nor 'NsNone'. So a @Choice@ requiring @wps@ or @wpg@ is taken,
-- and one requiring ink, 3D models, extended charts or anything newer falls
-- back.
defaultSupportedNs :: Ns -> Bool
defaultSupportedNs ns = case ns of
  NsOther -> False
  NsNone -> False
  NsWpc -> False
  NsWp14 -> False
  _ -> True

-- | The content of the one branch of an @mc:AlternateContent@ to process
-- (plan §7): the children of the __first__ @mc:Choice@ whose @Requires@
-- lists at least one prefix and whose every prefix resolves, in that
-- choice's own scope, to a supported namespace; otherwise the children of
-- the @mc:Fallback@; otherwise nothing. Exactly one branch, never both: a
-- shape with a DrawingML choice and a VML fallback is drawn once.
--
-- 'takeElement' applies this to every alternate content it builds, so a
-- parser working on trees never calls it. It is exported for the one
-- consumer that meets an alternate content as /events/: the body parser,
-- which streams into a body-level one instead of taking it whole.
selectAlternate :: (Ns -> Bool) -> Element -> [Node]
selectAlternate supported ac =
  case [ c | c <- childElems ac, elIs NsMc "Choice" c, ok c ] of
    (c : _) -> elKids c
    [] -> maybe [] elKids (child NsMc "Fallback" ac)
  where
    ok c = case attr NsNone "Requires" c of
      Nothing -> False
      Just req ->
        let ps = T.words req
        in not (null ps) && all (supported . resolvePrefix (elScope c)) ps

------------------------------------------------------------------------------
-- Relationships

-- | What a relationship id points at, as resolved by the package layer
-- (@Cmedit.Opc@, workstream A).
data RelTarget
  = RelPart !Text !Text
      -- ^ A part of this package: its canonical ZIP member name (the target
      -- resolved against the source part, percent-decoded, traversal out of
      -- the package rejected, present in the central directory), and the
      -- last segment of the relationship type (@image@, @chart@,
      -- @diagramData@, @hyperlink@, …; the same for Transitional and
      -- Strict). Both detached.
  | RelExternal !Text
      -- ^ @TargetMode="External"@: the target as written, for display only.
      -- __Never fetched, never opened__ (plan §7): not a URL, not a local
      -- path, not a UNC path.
  | RelMissing
      -- ^ No such id, or a target that is not in the package.
  deriving (Eq, Show)

-- | The relationships of the part being parsed, by id (@r:id@,
-- @r:embed@, @r:link@, @r:dm@, …). Supplied by workstream A as a pure
-- lookup over the part's already-read @.rels@; total.
type RelLookup = Text -> RelTarget

-- | A part with no relationships.
noRels :: RelLookup
noRels = const RelMissing
