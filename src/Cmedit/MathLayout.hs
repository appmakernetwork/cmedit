{-# OPTIONS_GHC -fno-omit-yields #-}
-- | OMML equations for the graphical page view (plan 0043, workstream F): a
-- 'MathIR' in, a measured box of drawing commands out.
--
-- __'MathParseEnv' and the signatures of 'parseMath' and 'layoutMath' are
-- a frozen contract__ (@docs\/plans\/incomplete\/0043-contracts.md@);
-- workstream F owns the bodies and everything else in this module (its
-- @MathBox@ engine included). F owns both halves, the OMML parser and the
-- typesetter; workstream A only calls 'parseMath' where it meets an
-- equation.
--
-- __Constants.__ The typesetter starts from TeX-style constants scaled
-- from the font size (rule thickness, axis height, script shifts), with
-- glyph shape available only through the kit's @tkGlyphBox@. If it turns
-- out to need the OpenType MATH table (constants, glyph variants,
-- assemblies), that is a contract extension to request from the
-- coordinator, not something to reach around the kit for.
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
    -- * Typesetting
  , layoutMath
  ) where

import qualified Data.Text as T

import Cmedit.DocModel
import Cmedit.DocObject
import Cmedit.Geom (Pt(..))
import Cmedit.XmlNs (Element)

-- | What 'parseMath' needs from the document parser.
data MathParseEnv = MathParseEnv
  { meBase     :: !RunProps
      -- ^ The resolved run properties in force where the equation stands
      -- (the paragraph mark's, for a display equation): they become
      -- 'maProps', giving the equation its size and colour.
  , meRunProps :: RunProps -> Element -> RunProps
      -- ^ Apply a @w:rPr@ element found inside a math run (@m:r@) to
      -- inherited properties, with the document's whole style cascade:
      -- workstream A's resolver, passed in so this module needs none of A's
      -- modules. Total. F uses the result's colour and, for an @m:nor@
      -- run, its fonts.
  }

-- | Read an equation: the element is an @m:oMath@ (inline) or an
-- @m:oMathPara@ (display; its @m:oMath@ children become one equation,
-- separated as rows of an 'MEqArr' when there are several).
--
-- The contract: total for any element; nesting is cut at 'maxMathDepth'
-- (deeper arguments become empty); every 'Text' is detached. 'Nothing'
-- means the element is not an equation at all: the caller then drops it.
-- The strings are notes for 'dmNotes'.
--
-- PLACEHOLDER (WS F): reads nothing.
parseMath :: MathParseEnv -> Element -> (Maybe MathIR, [String])
parseMath _ _ = (Nothing, ["equations are not read yet"])

-- | Typeset an equation.
--
-- The 'Twip64' is the width available (the column's, for a display
-- equation); an implementation may use it to break a display equation at a
-- relation and otherwise ignores it. The result's 'orW', 'orH' and 'orBase'
-- are what the equation needs, all non-negative with @orBase <= orH@; the
-- commands are in object-local points with the box's top-left at the
-- origin. Total for every 'MathIR' and bounded by 'maxMathDepth' (deeper
-- arguments are treated as empty).
--
-- PLACEHOLDER (WS F): the equation's characters set in a row in reading
-- order, structure ignored, with a note.
layoutMath :: TextKit -> MathIR -> Twip64 -> ObjResult
layoutMath kit ma _avail =
  let txt = T.concat (concatMap (flat maxMathDepth) (maBody ma))
      rp = maProps ma
      ext = tkMeasure kit rp txt
      h = teAsc ext + teDesc ext
  in ObjResult
       { orW = teW ext, orH = h, orBase = teAsc ext
       , orCmds = tkDraw kit rp (Pt 0 (twip64ToPt (teAsc ext))) txt
       , orNotes = ["equations are shown as plain text"] }
  where
    flat :: Int -> MathNode -> [T.Text]
    flat d node
      | d <= 0 = []
      | otherwise =
          let row = concatMap (flat (d - 1))
              rows = concatMap row
          in case node of
               MRun _ t -> [t]
               MAlign -> []
               MFrac _ a b -> row a ++ [T.singleton '/'] ++ row b
               MRad _ a b -> T.singleton '\x221a' : row a ++ row b
               MSup a b -> row a ++ row b
               MSub a b -> row a ++ row b
               MSubSup a b c -> row a ++ row b ++ row c
               MPre a b c -> row a ++ row b ++ row c
               MNary ch _ _ _ _ a b c -> T.singleton ch : row a ++ row b ++ row c
               MDelim o _ c _ es -> maybe [] (pure . T.singleton) o ++ rows es ++ maybe [] (pure . T.singleton) c
               MMatrix _ _ rs -> concatMap rows rs
               MEqArr rs -> rows rs
               MAcc _ a -> row a
               MBar _ a -> row a
               MBorderBox _ _ _ _ _ _ a -> row a
               MBox a -> row a
               MFunc a b -> row a ++ row b
               MLimLow a b -> row a ++ row b
               MLimUpp a b -> row a ++ row b
               MGroupChr _ _ a -> row a
               MPhantom shown _ a -> if shown then row a else []
