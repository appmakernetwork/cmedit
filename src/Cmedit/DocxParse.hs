{-# OPTIONS_GHC -fno-omit-yields #-}
{-# LANGUAGE BangPatterns #-}
{-# LANGUAGE OverloadedStrings #-}
-- | A Word package to a resolved document model (plan 0043, workstream A):
-- the entry point the driver calls.
--
-- __'Package', 'docxPartsToRead' and the signature of 'parseDocx' are a
-- frozen contract__ (@docs\/plans\/incomplete\/0043-contracts.md@);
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
  , parseDocx
    -- * The canonical paragraph ordinal
  , canonicalSkipped
  , canonicalParCount
  ) where

import qualified Data.ByteString as BS
import Data.List (sortOn)
import Data.Text (Text)
import qualified Data.Text as T

import Cmedit.DocModel
import Cmedit.XmlNs (Ns(..), NsEvent(..), QName(..))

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
-- name order.
--
-- A pure function of the member list, so the driver and the parser agree
-- on what was offered. (Following relationships to find parts would be
-- more exact, and is what the parser does with what it is given; listing
-- by name needs no parsing before the reads.)
docxPartsToRead :: [Text] -> [Text]
docxPartsToRead names = take maxDocParts (map snd (sortOn fst [ (rank n, n) | n <- names, wanted n ]))
  where
    wanted n =
      let l = T.toLower n
      in (".xml" `T.isSuffixOf` l || ".rels" `T.isSuffixOf` l)
         && not (any (`T.isInfixOf` l) ["/media/", "/embeddings/", "/fonts/", "customxml/"])
    rank :: Text -> (Int, Text)
    rank n =
      let l = T.toLower n
          base = snd (T.breakOnEnd "/" l)
          tier :: Int
          tier | l == "[content_types].xml" = 0
               | l == "_rels/.rels" = 1
               | base == "document.xml" = 2
               | base == "document.xml.rels" = 3
               | base `elem` ["styles.xml", "numbering.xml", "settings.xml", "fonttable.xml"] = 4
               | "theme" `T.isPrefixOf` base = 4
               | "footnotes" `T.isPrefixOf` base || "endnotes" `T.isPrefixOf` base = 5
               | "header" `T.isPrefixOf` base || "footer" `T.isPrefixOf` base = 6
               | "docprops/" `T.isPrefixOf` l = 7
               | otherwise = 8
      in (tier, l)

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
--   with the shared resolver of plan §4.3 (@_rels\/.rels@ first, then
--   @Cmedit.Docx.docxBodyMember@'s path fallback), so a crafted archive
--   cannot show one document in each view.
-- * Work and memory are bounded by the bounds of "Cmedit.DocModel"
--   whatever the parts declare.
--
-- The map between reflow paragraphs and canonical ordinals that the editor
-- keeps for Alt+T is not returned here: it belongs to the /reflow/ mapping
-- (@Cmedit.Docx.docxParsIndexed@, also A's), which reads one member and
-- must stay cheap.
--
-- PLACEHOLDER (WS A): an empty document and a note.
parseDocx :: Package -> DocModel
parseDocx _ = emptyDocModel { dmNotes = ["this document's pages are not read yet"] }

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
