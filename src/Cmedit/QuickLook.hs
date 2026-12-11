{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | Quick Look in the folder view (plan 0050, section 4a): Space on a tile
-- shows a large preview of it over the grid without opening it.
--
-- Pure and Editor-independent, like "Cmedit.DirView": the model (what is
-- previewed, which page, what the driver's job answered), the request the
-- driver works from ('QLWant'), the kind dispatch, the panel's geometry
-- (shared by the renderer, the hub's clicks and the driver's overlay, so a
-- picture and its cells can never disagree), and the header and footer
-- text. The decoding is the driver's ("Cmedit.Preview", run as a job); a
-- picture's pixels stay in the driver, the hub only knows its size.
module Cmedit.QuickLook
  ( -- * Kinds
    QLKind(..)
  , qlKindFor
  , qlKindName
    -- * The request and the answer
  , QLWant(..)
  , QLResult(..)
  , QLBody(..)
  , QLLine(..)
  , qlCacheKey
    -- * The model
  , QuickLook(..)
  , newQuickLook
  , qlRetarget
  , qlTurnPage
  , qlLanded
  , qlShown
  , qlPagesKnown
    -- * Geometry
  , QLGeom(..)
  , qlGeom
  , qlBodyPx
  , qlPicRect
  , qlCardIconPx
  , qlCardIconPxFor
  , qlCardLayout
  , qlCloseCol
    -- * Text
  , qlHeader
  , qlFooter
  , textPreviewLines
  , wrapPreview
  , fmtBytes
    -- * Bounds
  , maxQLBoxSide
  , maxQLBoxPixels
  , maxQLTextBytes
  , maxQLLines
  , maxQLLineChars
  ) where

import Data.Char (toLower, isControl)
import qualified Data.ByteString as BS
import Data.Text (Text)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import qualified Data.Text.Encoding.Error as TE
import System.FilePath (takeExtension)

import Cmedit.DirView (DirEntry(..), fmtModifiedFull)
import Cmedit.Icons (IconKind(..), iconLabel)
import Cmedit.Syntax (TokRun(..))
import Cmedit.Width (strCells, takeCells)

------------------------------------------------------------------------------
-- Kinds

-- | What a preview of a file is made of. The loader may still change its
-- mind on the content (a picture with a text extension, a binary file with
-- none), so this decides what is /tried/ first.
data QLKind
  = QKImage      -- ^ Any picture the image view opens, and SVG: fitted to the panel.
  | QKPdf        -- ^ A page, rendered; PgUp/PgDn turn.
  | QKDocx       -- ^ The first page, laid out and painted (else its text).
  | QKBook       -- ^ An EPUB: its cover (else its text).
  | QKDoc        -- ^ ODT and RTF: the reading view's text.
  | QKSheet      -- ^ XLSX and ODS: the first sheet as a table.
  | QKPackage    -- ^ ODP, ODG, PPTX: the picture the package carries (else a card).
  | QKText       -- ^ Text and code: the first screenful, highlighted.
  | QKFolder     -- ^ Counts and total size of what is directly inside.
  | QKOther      -- ^ The kind's large icon and what is known about the file.
  deriving (Eq, Ord, Show)

-- | The kind of preview to try for a path (by name; @isDir@ for folders).
qlKindFor :: FilePath -> Bool -> IconKind -> QLKind
qlKindFor p isDir ik
  | isDir = QKFolder
  | ext `elem` imageExts = QKImage
  | ext == ".pdf" = QKPdf
  | ext `elem` [".docx", ".docm", ".dotx", ".dotm"] = QKDocx
  | ext == ".epub" = QKBook
  | ext `elem` [".odt", ".ott", ".fodt", ".rtf"] = QKDoc
  | ext `elem` [".xlsx", ".xlsm", ".ods", ".ots"] = QKSheet
  | ext `elem` [".odp", ".otp", ".odg", ".otg", ".pptx", ".ppsx", ".potx"] = QKPackage
  | ik `elem` textKinds = QKText
  -- (no extension, or one we do not know: the loader looks at the bytes)
  | ik == IkFile = QKText
  | otherwise = QKOther
  where
    ext = map toLower (takeExtension p)
    imageExts = [ ".png", ".jpg", ".jpeg", ".jpe", ".jfif", ".gif", ".bmp", ".dib", ".webp", ".jxl"
                , ".ppm", ".pgm", ".pbm", ".pnm", ".svg", ".svgz" ]
    textKinds = [ IkText, IkMarkdown, IkCode, IkHaskell, IkPython, IkJavaScript, IkTypeScript, IkC
                , IkRust, IkGo, IkShell, IkHtml, IkXml, IkCss, IkSql, IkJson, IkConfig, IkBuild
                , IkLicense, IkLog, IkCsv ]

-- | A short name for the kind, for the header when nothing better is known.
qlKindName :: QLKind -> IconKind -> Text
qlKindName k ik = case k of
  QKFolder -> "Folder"
  _ -> T.pack (iconLabel ik)

------------------------------------------------------------------------------
-- The request and the answer

-- | What the driver is asked to make: the file, how to try it, which page,
-- and the body's size in pixels and cells. A change of any of these is a
-- new request, and an answer for any other is dropped ('qlLanded'). The
-- generation numbers the Quick Look session: Space starts a new one, so a
-- file changed on disk since it was last looked at is read again.
data QLWant = QLWant
  { qwPath   :: !FilePath
  , qwKind   :: !QLKind
  , qwIkind  :: !IconKind
  , qwSize   :: !(Maybe Integer)   -- ^ As listed.
  , qwGen    :: !Int
  , qwPage   :: !Int               -- ^ 1-based.
  , qwBoxPx  :: !(Int, Int)        -- ^ The body in pixels (clamped: 'maxQLBoxSide', 'maxQLBoxPixels').
  , qwCells  :: !(Int, Int)        -- ^ The body in cells.
  , qwCellPx :: !(Int, Int)
  } deriving (Eq, Ord, Show)

-- | The driver's cache key for an answer: the request without the kind
-- and icon (they follow from the path). Within one session (a generation)
-- stepping back to a file seen a moment ago finds its picture; a new
-- session reads the file again.
qlCacheKey :: QLWant -> (FilePath, Maybe Integer, Int, Int, (Int, Int), (Int, Int))
qlCacheKey w = (qwPath w, qwSize w, qwGen w, qwPage w, qwBoxPx w, qwCells w)

-- | One line of a text preview: the characters and their highlighting
-- ('Cmedit.Syntax.lexLineRuns'; none for prose and unknown languages).
data QLLine = QLLine !Text ![TokRun]
  deriving (Eq, Show)

-- | What fills the panel's body.
data QLBody
  = QBPicture !Int !Int       -- ^ A picture of this many pixels (the driver has them), centred.
  | QBText ![QLLine]          -- ^ Lines of cells from the top left (code is cut at the edge, prose arrives wrapped).
  | QBCard !Int !Int ![Text]  -- ^ An icon picture of this size, centred, with lines under it.
  | QBError !Text             -- ^ Why there is no preview.
  deriving (Eq, Show)

data QLResult = QLResult
  { qrWant  :: !QLWant
  , qrBody  :: !QLBody
  , qrFacts :: ![Text]          -- ^ Kind-specific: "JPEG · 4000 × 3000", "12 pages".
  , qrMTime :: !(Maybe Text)    -- ^ Modified, formatted in local time.
  , qrSize  :: !(Maybe Integer) -- ^ Size on disk, when stat'ed.
  , qrPages :: !(Maybe Int)     -- ^ Pages (a PDF), for PgUp/PgDn and the footer.
  } deriving (Eq, Show)

------------------------------------------------------------------------------
-- The model

-- | An open Quick Look. Global UI state (one at a time), tied to the folder
-- view it was opened in: 'qlDoc' is that document's id and 'qlDir' its
-- folder; the hub closes it when either stops being what is in front.
data QuickLook = QuickLook
  { qlDoc    :: !Int
  , qlDir    :: !FilePath
  , qlEntry  :: !DirEntry
  , qlGen    :: !Int
  , qlPage   :: !Int
  , qlResult :: !(Maybe QLResult)  -- ^ The newest answer (perhaps for a request before the current one).
  } deriving (Eq, Show)

newQuickLook :: Int -> FilePath -> DirEntry -> Int -> QuickLook
newQuickLook doc dir e gen = QuickLook
  { qlDoc = doc, qlDir = dir, qlEntry = e, qlGen = gen, qlPage = 1, qlResult = Nothing }

-- | Preview another tile (the selection moved), from page 1. The
-- generation stays: it numbers the Quick Look session (a fresh Space is a
-- fresh read), so stepping back to a file seen a moment ago can reuse the
-- driver's picture of it. The old answer is kept until the new one lands,
-- but 'qlShown' no longer shows it.
qlRetarget :: DirEntry -> QuickLook -> QuickLook
qlRetarget e ql
  | dePath e == dePath (qlEntry ql) && deSize e == deSize (qlEntry ql) = ql
  | otherwise = ql { qlEntry = e, qlPage = 1 }

-- | Turn @d@ pages (a PDF), within the pages the last answer reported.
-- 'Nothing' when there is nothing to turn.
qlTurnPage :: Int -> QuickLook -> Maybe QuickLook
qlTurnPage d ql = do
  n <- qlPagesKnown ql
  let p = max 1 (min n (qlPage ql + d))
  if p == qlPage ql then Nothing else Just ql { qlPage = p }

-- | The page count the newest answer for this file reported.
qlPagesKnown :: QuickLook -> Maybe Int
qlPagesKnown ql = case qlResult ql of
  Just r | qwPath (qrWant r) == dePath (qlEntry ql), qwGen (qrWant r) == qlGen ql -> qrPages r
  _ -> Nothing

-- | An answer arrived for @w@: kept only when @w@ is what is wanted now
-- (the caller passes the current request).
qlLanded :: Maybe QLWant -> QLResult -> QuickLook -> QuickLook
qlLanded cur r ql
  | Just (qrWant r) == cur = ql { qlResult = Just r }
  | otherwise = ql

-- | The answer to show for the current request, if one is in: the same
-- file, generation and page. (One made for another body size still shows
-- while the new one is made, unless its picture no longer fits.)
qlShown :: Maybe QLWant -> QuickLook -> Maybe QLResult
qlShown cur ql = do
  r <- qlResult ql
  w <- cur
  let rw = qrWant r
  if qwPath rw == qwPath w && qwGen rw == qwGen w && qwPage rw == qwPage w && fits (qrBody r) w
    then Just r else Nothing
  where
    fits (QBPicture pw ph) w = pw <= fst (qwBoxPx w) && ph <= snd (qwBoxPx w)
    fits (QBCard pw ph _) w = pw <= fst (qwBoxPx w) && ph <= snd (qwBoxPx w)
    fits _ _ = True

------------------------------------------------------------------------------
-- Geometry
--
-- The panel covers the folder view's grid: every row under the header bar
-- and the counts line, the text area's full width. Its first row is a
-- title bar (name, size, date, facts; a close button at the right), its
-- last a footer (position, keys); the body between them has a one-cell
-- margin either side.

data QLGeom = QLGeom
  { qgRow    :: !Int
  , qgCol    :: !Int
  , qgW      :: !Int
  , qgH      :: !Int
  , qgBody   :: !(Int, Int, Int, Int)   -- ^ (row, col, width, height) in cells.
  } deriving (Eq, Show)

-- | The panel for a text area @(top, left, width, height)@ whose first
-- @hdr@ rows are the folder view's header.
qlGeom :: Int -> (Int, Int, Int, Int) -> QLGeom
qlGeom hdr (top, left, w, h) =
  let r = top + hdr
      ph = max 0 (h - hdr)
      bw = max 0 (w - 2)
      bh = max 0 (ph - 2)
  in QLGeom r left (max 0 w) ph (r + 1, left + 1, bw, bh)

-- | The body's size in pixels for a cell size, clamped to 'maxQLBoxSide'
-- per side and 'maxQLBoxPixels' in all (aspect kept).
qlBodyPx :: QLGeom -> (Int, Int) -> (Int, Int)
qlBodyPx g (cw, ch) =
  let (_, _, bw, bh) = qgBody g
      w0 = max 1 (bw * max 1 cw); h0 = max 1 (bh * max 1 ch)
      k1 = min 1 (fromIntegral maxQLBoxSide / fromIntegral (max w0 h0)) :: Double
      k2 = min 1 (sqrt (fromIntegral maxQLBoxPixels / (fromIntegral w0 * fromIntegral h0)))
      k = min k1 k2
  in (max 1 (floor (fromIntegral w0 * k)), max 1 (floor (fromIntegral h0 * k)))

-- | Where a @pw x ph@ picture goes: the cells it covers, centred in the
-- body (and never outside it).
qlPicRect :: QLGeom -> (Int, Int) -> (Int, Int) -> (Int, Int, Int, Int)
qlPicRect g (cw0, ch0) (pw, ph) =
  let (br, bc, bw, bh) = qgBody g
      cw = max 1 cw0; ch = max 1 ch0
      wc = max 1 (min bw ((pw + cw - 1) `div` cw))
      hc = max 1 (min bh ((ph + ch - 1) `div` ch))
  in (br + (bh - hc) `div` 2, bc + (bw - wc) `div` 2, wc, hc)

-- | The edge of a card's icon in pixels: as large as leaves room for
-- @nLines@ lines and a gap under it, at most 192.
qlCardIconPx :: QLGeom -> (Int, Int) -> Int -> Int
qlCardIconPx g px nLines = let (_, _, bw, bh) = qgBody g in qlCardIconPxFor (bw, bh) px nLines

-- | 'qlCardIconPx' for a body of @(width, height)@ cells (the loader has
-- the request's, not the geometry).
qlCardIconPxFor :: (Int, Int) -> (Int, Int) -> Int -> Int
qlCardIconPxFor (bw, bh) (cw0, ch0) nLines =
  let cw = max 1 cw0; ch = max 1 ch0
      rowsFree = bh - nLines - 1
  in max 0 (minimum [192, bw * cw, rowsFree * ch])

-- | A card: the icon's cells and the rows of its lines (each centred).
qlCardLayout :: QLGeom -> (Int, Int) -> (Int, Int) -> [Text] -> ((Int, Int, Int, Int), [(Int, Int, Text)])
qlCardLayout g (cw0, ch0) (iw, ih) ls =
  let (br, bc, bw, bh) = qgBody g
      cw = max 1 cw0; ch = max 1 ch0
      wc = if iw <= 0 then 0 else max 1 (min bw ((iw + cw - 1) `div` cw))
      hc = if ih <= 0 then 0 else max 1 ((ih + ch - 1) `div` ch)
      n = length ls
      total = hc + (if hc > 0 then 1 else 0) + n
      top = br + max 0 ((bh - total) `div` 2)
      icon = (top, bc + (bw - wc) `div` 2, wc, hc)
      ly = top + hc + (if hc > 0 then 1 else 0)
      place k t = let s = takeCells bw (T.unpack t)
                      tw = strCells s
                  in (ly + k, bc + max 0 ((bw - tw) `div` 2), T.pack s)
  in (icon, [ place k t | (k, t) <- zip [0 ..] ls, ly + k < br + bh ])

-- | The close button's first column (it is three cells, @[×]@), at the
-- right of the title bar.
qlCloseCol :: QLGeom -> Int
qlCloseCol g = qgCol g + qgW g - 4

------------------------------------------------------------------------------
-- Text

-- | The title bar: the name, then what is known about the file (size,
-- modified time, the kind's facts) once the job has said; before that the
-- listed size and the kind.
qlHeader :: DirEntry -> QLKind -> Maybe QLResult -> (Text, Text)
qlHeader e k mr =
  let size = case mr >>= qrSize of
        Just s -> Just s
        Nothing -> if deIsDir e then Nothing else deSize e
      facts = maybe [qlKindName k (deKind e)] qrFacts mr
      parts = filter (not . T.null)
                ( [ fmtBytes s | Just s <- [size], not (deIsDir e) ]
                  ++ [ t | Just t <- [date] ] ++ facts )
      -- the loader's fresh date, else the listing's (plan 0050, section 4b:
      -- the same format as the status bar and the details list) until it lands
      date = case mr >>= qrMTime of
        Just t -> Just t
        Nothing -> T.pack . fmtModifiedFull (deTzMin e) <$> deMtime e
  in (deName e, T.intercalate " \x00b7 " parts)

-- | The footer: the position among the tiles, and the keys. Over the
-- details list (@list@, plan 0050 section 4b) the up and down arrows are
-- the ones named: they step one entry there, as left and right do.
qlFooter :: Bool -> Int -> Int -> QLKind -> Maybe Int -> Int -> (Text, Text)
qlFooter list i n _ pages page =
  let pos = if n > 0 then T.pack (show (i + 1) ++ " of " ++ show n) else ""
      paging = case pages of
        Just p | p > 1 -> ["PgUp/PgDn page " <> T.pack (show page) <> " of " <> T.pack (show p)]
        _ -> []
  in (pos, T.intercalate "  \x00b7  " (paging ++ [(if list then "\x2191\x2193" else "\x2190\x2192") <> " Previous/Next", "\x21b5 Open", "Space Close"]))

-- | A text file's first lines from its first bytes (at most @n@ lines, each
-- at most 'maxQLLineChars' characters): 'Nothing' when the bytes look
-- binary (a NUL). Invalid UTF-8 shows as U+FFFD; CR LF and a BOM go;
-- other control characters but tab show as U+FFFD (the renderer would
-- drop them anyway).
textPreviewLines :: Int -> BS.ByteString -> Maybe [Text]
textPreviewLines n bs
  | BS.elem 0 bs = Nothing
  | otherwise =
      let t0 = TE.decodeUtf8With TE.lenientDecode bs
          t1 = maybe t0 id (T.stripPrefix "\xfeff" t0)
          ls = take (max 0 n) (T.lines t1)
          clean = T.map (\c -> if c /= '\t' && isControl c then '\xfffd' else c)
                  . T.take maxQLLineChars . T.dropWhileEnd (== '\r')
      in Just (map clean ls)

-- | Prose wrapped to @w@ cells (words kept whole where they fit; a word
-- longer than the line is cut), at most @n@ lines; empty paragraphs stay
-- as blank lines.
wrapPreview :: Int -> Int -> [Text] -> [Text]
wrapPreview w n paras = take (max 0 n) (concatMap wrapOne paras)
  where
    wrapOne p
      | T.null (T.strip p) = [""]
      | otherwise = go [] 0 (T.words p)
    go acc _ [] = [T.unwords (reverse acc) | not (null acc)]
    go acc used (x : xs)
      | xw > w, null acc = let s = T.pack (takeCells w (T.unpack x))
                           in s : go [] 0 (T.drop (T.length s) x : xs)
      | null acc = go [x] xw xs
      | used + 1 + xw <= w = go (x : acc) (used + 1 + xw) xs
      | otherwise = T.unwords (reverse acc) : go [] 0 (x : xs)
      where xw = strCells (T.unpack x)

-- | A size for people: bytes, then KB, MB, GB with one decimal.
fmtBytes :: Integer -> Text
fmtBytes n
  | n < 1024 = T.pack (show n ++ " B")
  | n < 1024 * 1024 = oneDp 1024 "KB"
  | n < 1024 * 1024 * 1024 = oneDp (1024 * 1024) "MB"
  | otherwise = oneDp (1024 * 1024 * 1024) "GB"
  where oneDp u s = T.pack (show (n `div` u) ++ "." ++ show ((n * 10 `div` u) `mod` 10) ++ " " ++ s)

------------------------------------------------------------------------------
-- Bounds

-- | The largest picture side a preview is made at.
maxQLBoxSide :: Int
maxQLBoxSide = 4096

-- | The most pixels a preview picture has (48 MB of RGBA).
maxQLBoxPixels :: Int
maxQLBoxPixels = 12 * 1000 * 1000

-- | The most bytes of a text file read for its preview.
maxQLTextBytes :: Int
maxQLTextBytes = 64 * 1024

-- | The most lines a text preview holds (a screenful is fewer).
maxQLLines :: Int
maxQLLines = 400

-- | The most characters of one line kept.
maxQLLineChars :: Int
maxQLLineChars = 1000
