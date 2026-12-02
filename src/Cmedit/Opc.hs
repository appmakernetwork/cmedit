{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# OPTIONS_GHC -fno-omit-yields #-}
{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE OverloadedStrings #-}
-- | The Open Packaging Conventions layer of the DOCX page view (plan 0043
-- §3.1, workstream A): part names, @[Content_Types].xml@, relationship
-- parts, and the one place a relationship target becomes a ZIP member name.
--
-- __Every target is resolved here, and resolution is a lookup, never an
-- access.__ A target is resolved against its source part's directory,
-- percent-decoded, normalised segment by segment, and then looked up in the
-- archive's central directory (case-insensitively, as OPC part names are).
-- A target that climbs out of the package root, carries a scheme or a drive
-- letter, or names nothing in the directory is 'RelMissing'; a
-- @TargetMode="External"@ target is 'RelExternal' and is __never__ fetched,
-- opened or resolved (plan §7: no URL, no local path, no UNC path, so no
-- NTLM leak and no SSRF). Nothing in this module does IO; the worst a
-- hostile package can do is name a member that does not exist.
--
-- It also owns the shared body-part resolver of plan §4.3
-- ('officeDocumentTarget'), which "Cmedit.Docx" and "Cmedit.DocxParse" both
-- call so that a crafted archive cannot show one document in the reflow
-- view and another in the page view, and the embedded-font
-- de-obfuscation ('deobfuscateFont'), which the driver applies to an
-- @.odttf@ member before handing it to @Cmedit.Font.parseFont@.
module Cmedit.Opc
  ( -- * Part names
    MemberIndex
  , memberIndex
  , memberIndexFor
  , lookupMember
  , resolveTarget
  , relsPartFor
  , partDir
  , percentDecode
    -- * Relationships
  , Rel(..)
  , parseRels
  , relTypeName
  , relTargetOf
  , mkRelLookup
  , relsOfKind
  , maxRels
    -- * Content types
  , ContentTypes(..)
  , parseContentTypes
  , contentTypeOf
  , mainDocumentTypes
    -- * The body part
  , officeDocumentTarget
    -- * Embedded fonts
  , fontKeyBytes
  , deobfuscateFont
  ) where

import Data.Bits (xor)
import qualified Data.ByteString as BS
import Data.Char (digitToInt, isAsciiUpper, isHexDigit)
import Data.List (foldl')
import qualified Data.Map.Strict as M
import qualified Data.IntSet as IS
import qualified Data.Set as S
import Data.Maybe (mapMaybe)
import Data.Text (Text)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import qualified Data.Text.Encoding.Error as TE
import Data.Word (Word8)

import Cmedit.XmlNs

------------------------------------------------------------------------------
-- Part names

-- | The archive's central directory as a lookup: a normalised name (no
-- leading slash, lower case) to the member name as written. OPC part names
-- compare case-insensitively; the ZIP reader needs the name as written.
-- Answered from up to four tables, each built only when first consulted:
-- names as written (less a leading slash) and case-folded, over every
-- member ('memberIndex') or, for 'memberIndexFor', over just the members
-- that can answer the names it was told it would be asked (with the full
-- tables as the fallback for any other name). Folding or indexing every name
-- of a 400 000-member archive is most of the cost of opening it.
data MemberIndex = MemberIndex
  (Maybe (S.Set Text))   -- the folded names the restricted tables answer for
  (M.Map Text Text)      -- restricted, exact
  (M.Map Text Text)      -- restricted, folded
  (M.Map Text Text)      -- every member, exact
  (M.Map Text Text)      -- every member, folded

-- | An index of every member.
memberIndex :: [Text] -> MemberIndex
memberIndex names = MemberIndex Nothing M.empty M.empty (exactAll names) (foldedAll names)

-- 'reverse': where two names normalise alike, the first one listed wins.
exactAll, foldedAll :: [Text] -> M.Map Text Text
exactAll names = M.fromList [ (T.dropWhile (== '/') n, n) | n <- reverse names ]
foldedAll names = M.fromList [ (normKey n, n) | n <- reverse names ]

-- | An index for a known set of names to look up (the parts read and the
-- targets of their relationships): one pass over the members with a length
-- test before anything is folded, so its cost is a scan, not an index of
-- the whole archive. A name outside the set is still answered, from the
-- full tables, built on that first miss.
memberIndexFor :: S.Set Text -> [Text] -> MemberIndex
memberIndexFor wanted names =
  let exactW = S.map (T.dropWhile (== '/')) wanted
      foldW = S.map normKey wanted
      lens = IS.fromList (map T.length (S.toList foldW))
      -- One strict pass; where two names match one key, the first listed
      -- wins (as in 'memberIndex').
      firstWins = M.insertWith (\_ old -> old)
      exactR = foldl' (\ !m n -> let st = T.dropWhile (== '/') n
                                 in if IS.member (T.length st) lens && S.member st exactW then firstWins st n m else m)
                      M.empty names
      -- A name with no capital is its own fold: no copy for it.
      foldR = foldl' (\ !m n -> let st = T.dropWhile (== '/') n
                                in if not (IS.member (T.length st) lens) then m
                                   else let k = if T.any isAsciiUpper st then T.toLower st else st
                                        in if S.member k foldW then firstWins k n m else m)
                     M.empty names
  in MemberIndex (Just foldW) exactR foldR (exactAll names) (foldedAll names)

normKey :: Text -> Text
normKey = T.toLower . T.dropWhile (== '/')

-- | The member as written, if a part of this (normalised) name exists.
lookupMember :: MemberIndex -> Text -> Maybe Text
lookupMember (MemberIndex mw exR foR exA foA) n =
  let st = T.dropWhile (== '/') n
      k = normKey n
      look e f = case M.lookup st e of
        Just m -> Just m
        Nothing -> M.lookup k f
  in case mw of
       Just w | S.member k w -> look exR foR
       _ -> look exA foA

-- | The directory of a part (@"word/document.xml"@ → @"word"@; a part at the
-- root has the empty directory).
partDir :: Text -> Text
partDir p = case T.breakOnEnd "/" (T.dropWhile (== '/') p) of
  (d, _) | T.null d -> T.empty
         | otherwise -> T.dropEnd 1 d

-- | The relationship part of a part: @word\/document.xml@ →
-- @word\/_rels\/document.xml.rels@; the package itself (the empty name) →
-- @_rels\/.rels@.
relsPartFor :: Text -> Text
relsPartFor p0 =
  let p = T.dropWhile (== '/') p0
      (d, base) = T.breakOnEnd "/" p
  in if T.null p then "_rels/.rels" else T.concat [d, "_rels/", base, ".rels"]

-- | Resolve an internal relationship target against its source part, to a
-- normalised part name (no leading slash). 'Nothing' when the target cannot
-- be a part of this package: empty, a scheme or drive letter (@:@), a UNC or
-- protocol-relative path (@\\\\@, @\/\/@), a backslash anywhere, or a @..@
-- that climbs out of the package root. A fragment (@#…@) is dropped and
-- @%XX@ escapes are decoded (invalid escapes are kept literally).
resolveTarget :: Text -> Text -> Maybe Text
resolveTarget source target0 =
  let target = T.takeWhile (/= '#') (T.strip target0)
  in if T.null target || T.any (\c -> c == ':' || c == '\\' || c < ' ') target
        || "//" `T.isPrefixOf` target
       then Nothing
       else
         let decoded = percentDecode target
             absolute = "/" `T.isPrefixOf` decoded
             base = if absolute then [] else filter (not . T.null) (T.splitOn "/" (partDir source))
             segs = filter (not . T.null) (T.splitOn "/" decoded)
         in if T.any (\c -> c == '\\' || c < ' ' || c == ':') decoded then Nothing
            else fmap (T.intercalate "/" . reverse) (foldl' step (Just (reverse base)) segs)
  where
    step Nothing _ = Nothing
    step (Just acc) s
      | s == "." = Just acc
      | s == ".." = case acc of
          (_ : up) -> Just up
          [] -> Nothing
      | otherwise = Just (s : acc)

-- | Decode @%XX@ escapes as UTF-8 (lenient: an invalid sequence becomes
-- U+FFFD; a malformed escape is kept as written).
percentDecode :: Text -> Text
percentDecode t
  | not (T.any (== '%') t) = t
  | otherwise = TE.decodeUtf8With TE.lenientDecode (BS.pack (go (T.unpack t)))
  where
    go :: String -> [Word8]
    go ('%' : a : b : r) | isHexDigit a && isHexDigit b =
      fromIntegral (digitToInt a * 16 + digitToInt b) : go r
    go (c : r) = utf8 c ++ go r
    go [] = []
    utf8 c = BS.unpack (TE.encodeUtf8 (T.singleton c))

------------------------------------------------------------------------------
-- Relationships

-- | One @Relationship@ of a @.rels@ part, as written.
data Rel = Rel
  { relId       :: !Text
  , relType     :: !Text    -- ^ The last segment of the type URI (@image@, @officeDocument@).
  , relTarget   :: !Text    -- ^ As written.
  , relExternal :: !Bool    -- ^ @TargetMode="External"@.
  } deriving (Eq, Show)

-- | Relationships read from one part (a real one has a few dozen; a
-- hostile one is cut here).
maxRels :: Int
maxRels = 4096

-- | The relationships of a @.rels@ part, in document order, at most
-- 'maxRels'. Total: anything that is not a @Relationship@ with an @Id@ and
-- a @Target@ is ignored.
parseRels :: BS.ByteString -> [Rel]
parseRels bs = case parseTree bs of
  Nothing -> []
  Just (root, _) -> take maxRels (mapMaybe rel (childElems root))
  where
    rel e
      | elLocal e /= "Relationship" = Nothing
      | otherwise = do
          i <- attr NsNone "Id" e
          tg <- attr NsNone "Target" e
          let ty = maybe T.empty relTypeName (attr NsNone "Type" e)
              ext = maybe False ((== "external") . T.toLower . T.strip) (attr NsNone "TargetMode" e)
          Just (Rel (T.strip i) ty tg ext)

-- | The last path segment of a relationship type URI: the same for
-- Transitional and Strict (@…\/relationships\/image@ → @image@).
relTypeName :: Text -> Text
relTypeName u = T.copy (snd (T.breakOnEnd "/" (T.strip u)))

-- | What one relationship of a source part points at.
relTargetOf :: MemberIndex -> Text -> Rel -> RelTarget
relTargetOf idx source r
  | relExternal r = RelExternal (relTarget r)
  | otherwise = case resolveTarget source (relTarget r) >>= lookupMember idx of
      Just m -> RelPart m (relType r)
      Nothing -> RelMissing

-- | A total lookup over a part's relationships, by id (the first
-- definition of a duplicated id wins).
mkRelLookup :: MemberIndex -> Text -> [Rel] -> RelLookup
mkRelLookup idx source rels =
  let m = M.fromListWith (\_ old -> old) [ (relId r, relTargetOf idx source r) | r <- rels ]
  in \k -> M.findWithDefault RelMissing (T.strip k) m

-- | The targets of one relationship type, in the part's own order.
relsOfKind :: MemberIndex -> Text -> [Rel] -> Text -> [RelTarget]
relsOfKind idx source rels kind =
  [ relTargetOf idx source r | r <- rels, relType r == kind ]

------------------------------------------------------------------------------
-- Content types

-- | @[Content_Types].xml@: defaults by (lower-case) extension, overrides by
-- (normalised) part name.
data ContentTypes = ContentTypes
  { ctDefaults  :: !(M.Map Text Text)
  , ctOverrides :: !(M.Map Text Text)
  } deriving (Eq, Show)

parseContentTypes :: BS.ByteString -> ContentTypes
parseContentTypes bs = case parseTree bs of
  Nothing -> ContentTypes M.empty M.empty
  Just (root, _) ->
    let kids = take maxRels (childElems root)
        defs = [ (T.toLower (T.strip e), T.strip c)
               | k <- kids, elLocal k == "Default"
               , Just e <- [attr NsNone "Extension" k], Just c <- [attr NsNone "ContentType" k] ]
        ovs = [ (normKey (T.strip p), T.strip c)
              | k <- kids, elLocal k == "Override"
              , Just p <- [attr NsNone "PartName" k], Just c <- [attr NsNone "ContentType" k] ]
    in ContentTypes (M.fromList defs) (M.fromList ovs)

-- | The content type of a part: its override, else its extension's
-- default.
contentTypeOf :: ContentTypes -> Text -> Maybe Text
contentTypeOf ct p = case M.lookup (normKey (percentDecode p)) (ctOverrides ct) of
  Just c -> Just c
  Nothing ->
    let ext = T.toLower (snd (T.breakOnEnd "." p))
    in if T.null ext then Nothing else M.lookup ext (ctDefaults ct)

-- | Content types of a WordprocessingML main part (document, template,
-- macro-enabled document and template), Transitional and Strict.
mainDocumentTypes :: [Text]
mainDocumentTypes =
  [ "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"
  , "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml"
  , "application/vnd.ms-word.document.macroEnabled.main+xml"
  , "application/vnd.ms-word.template.macroEnabledTemplate.main+xml" ]

------------------------------------------------------------------------------
-- The body part

-- | The main document part named by the package relationships
-- (@_rels\/.rels@, type @officeDocument@), resolved and present in the
-- archive; failing that, the one part whose content-type override is a
-- WordprocessingML main part. 'Nothing' when neither says (the caller then
-- falls back to the path heuristic, @Cmedit.Docx.docxBodyMember@).
--
-- The first half of the shared resolver of plan §4.3; see
-- @Cmedit.Docx.docxBodyResolve@ for the whole of it.
officeDocumentTarget :: [Text] -> Maybe BS.ByteString -> Maybe BS.ByteString -> Maybe Text
officeDocumentTarget names mRels mCt =
  -- Linear in the member count (no index is built: the resolver looks up
  -- a handful of names, and a hostile archive may list 400 000).
  let findMember p = case filter ((== p) . T.dropWhile (== '/')) names of
        (m : _) -> Just m
        [] -> let k = normKey p
                  n = T.length k
              in case filter (\m -> T.length (T.dropWhile (== '/') m) == n && normKey m == k) names of
                   (m : _) -> Just m
                   [] -> Nothing
      byRel = case mRels of
        Nothing -> Nothing
        Just bs -> case [ m | r <- take 64 (parseRels bs), relType r == "officeDocument", not (relExternal r)
                            , Just p <- [resolveTarget "" (relTarget r)], Just m <- [findMember p] ] of
          (m : _) -> Just m
          [] -> Nothing
      byCt = case mCt of
        Nothing -> Nothing
        Just bs ->
          let ct = parseContentTypes bs
              mains = S.fromList [ p | (p, c) <- M.toList (ctOverrides ct), c `elem` mainDocumentTypes ]
          in case [ m | m <- names, S.member (normKey m) mains ] of
               [m] -> Just m
               _ -> Nothing
  in case byRel of
       Just m -> Just m
       Nothing -> byCt

------------------------------------------------------------------------------
-- Embedded fonts

-- | The 16 key bytes of a @w:fontKey@ GUID (@{XXXXXXXX-XXXX-…}@): its 32
-- hexadecimal digits read as bytes, in /reverse/ order (ECMA-376 Part 1
-- §17.8.1). 'Nothing' unless the GUID has exactly 32 hex digits.
fontKeyBytes :: Text -> Maybe [Word8]
fontKeyBytes guid =
  let clean = T.filter (\c -> c /= '{' && c /= '}' && c /= '-') (T.strip guid)
  in if T.length clean /= 32 || not (T.all isHexDigit clean) then Nothing
     else Just (reverse (pairs (T.unpack clean)))
  where
    pairs (a : b : r) = fromIntegral (digitToInt a * 16 + digitToInt b) : pairs r
    pairs _ = []

-- | De-obfuscate an embedded font (@.odttf@): XOR its first 32 bytes, or
-- as many as it has, with the key ('fontKeyBytes', applied twice over:
-- bytes 0–15 and 16–31 each XOR the 16 key bytes in order), as ECMA-376
-- Part 1 §17.8.1 specifies and LibreOffice's reader does (its key positions
-- 35, 33, …, 1 of the braced GUID are the same reversed byte order). Pure
-- and total: 'Nothing' only for a malformed key; a font shorter than 32
-- bytes is XORed as far as it goes (and will then fail to parse, which is
-- the font reader's business, not this function's). The result is what
-- @Cmedit.Font.parseFont@ expects. The one de-obfuscator: the driver calls
-- this.
deobfuscateFont :: Text -> BS.ByteString -> Maybe BS.ByteString
deobfuscateFont guid bs = do
  key <- fontKeyBytes guid
  let n = min 32 (BS.length bs)
      hdr = BS.pack (zipWith xor (BS.unpack (BS.take n bs)) (cycle key))
  Just (hdr <> BS.drop n bs)
