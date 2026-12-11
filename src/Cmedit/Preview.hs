{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# LANGUAGE RankNTypes #-}
-- | Pictures and previews of documents (plan 0050, section 4a): the
-- folder view's thumbnails of PDFs, Word documents, e-books, OpenDocument
-- and Office packages and text files, and what Quick Look shows for every
-- kind of file.
--
-- A dispatcher over what the editor already reads, never a decoder of its
-- own: "Cmedit.Thumb" for pictures, "Cmedit.PdfObj" and "Cmedit.PdfRender"
-- for a PDF's page, the page view's layout pipeline for a DOCX (through
-- 'peDocxPage', which the driver owns), "Cmedit.Epub" for a book's cover,
-- the reading views for a document's text ('peDocText'), "Cmedit.FineFont"
-- for a text file's mini page. Everything runs on a driver job; nothing
-- here touches the editor.
--
-- Bounded like the readers it calls (their own caps apply: 'maxPdfBytes',
-- the archive budget, 'Thumb.maxThumbFileBytes'), plus its own: a text
-- file is read for 'maxMiniPageBytes' or 'QL.maxQLTextBytes' bytes, a
-- folder summary stops at 'DV.maxDirEntries' entries, a raster at the
-- vector budget. Only regular files are opened (a FIFO or device would
-- block or be consumed). Every failure is a 'Left' (a thumbnail falls back
-- to the kind's icon, Quick Look says why), and any synchronous exception
-- becomes one; asynchronous ones (a cancelled job) propagate.
module Cmedit.Preview
  ( PreviewEnv(..)
  , ArchiveOpener(..)
  , DocPreview(..)
    -- * Thumbnails of documents
  , docThumbable
  , heavyDocThumb
  , docThumbnail
    -- * Quick Look
  , quickLookLoad
    -- * Pure parts (exposed for the tests)
  , packageThumbMember
  , miniPageLines
  , maxMiniPageBytes
  , sceneFitRGBA
  , tableLines
  , hardWrap
  , pageFacts
    -- * PDF limits
  , PdfLimits(..)
  , PdfKey
  , thumbPdfLimits
  , qlPdfLimits
  , pdfPageScene
  , friendlyIOError
  ) where

import Data.IORef (IORef, readIORef, writeIORef)
import System.IO.Error (isAlreadyInUseError, isDoesNotExistError, isEOFError, isFullError, isPermissionError)
import Control.Exception (SomeAsyncException, SomeException, evaluate, fromException, throwIO, try)
import Control.Monad (forM)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Internal as BI
import qualified Data.ByteString.Unsafe as BU
import Data.Char (toLower)
import Data.Maybe (listToMaybe)
import Data.Text (Text)
import qualified Data.Text as T
import Data.Time (getTimeZone, timeZoneMinutes)
import Data.Word (Word8)
import Foreign.Storable (pokeByteOff)
import System.Directory (canonicalizePath, listDirectory)
import System.FilePath (takeExtension, (</>))
import System.IO (IOMode(ReadMode), hFileSize, withBinaryFile)

import Cmedit.DirView (fmtModifiedFull, maxDirEntries)
import Cmedit.Epub (containerPath, epubCoverHref, epubOpfPath, epubSpine, epubTitle, firstImageHref)
import Cmedit.FineFont (miniPageRows, renderMiniPage)
import Cmedit.Font (Font)
import Cmedit.FontSys (FontRequest)
import Cmedit.Geom (Rect(..))
import Cmedit.Icons (IconKind(..), iconImage, iconKindFor, iconLabel)
import Cmedit.Image (Image(..), sniffImage)
import qualified Cmedit.PdfObj as PO
import qualified Cmedit.PdfRender as PR
import Cmedit.QuickLook
import Cmedit.Scene (Scene(..))
import Cmedit.Svg (sniffSvg)
import Cmedit.Syntax (initialState, langForPath, lexLineRuns)
import Cmedit.Term (EntryStat(..), listStat, statEntry)
import Cmedit.Thumb (Thumb(..), thumbnailBytes, thumbnailFile)
import Cmedit.VecView (imageRGBA, rasterVecWith, vecDims, maxVecRasterPixels)
import Cmedit.Width (strCells, takeCells)

-- | What the driver lends the loaders: things that live with it (the
-- archive reader and its budgets, the font provider, the DOCX page
-- pipeline, the reading views' text).
data PreviewEnv = PreviewEnv
  { peArchive  :: !ArchiveOpener
  , pePdfFonts :: [FontRequest] -> IO [(FontRequest, (Int, Font))]
    -- ^ Substitutes for the fonts a PDF page does not embed.
  , peDocxPage :: FilePath -> IO (Either String Scene)
    -- ^ A Word document's first page, laid out and painted.
  , peDocText  :: FilePath -> IO (Either String DocPreview)
    -- ^ What the reading view of a document shows, as text.
  , pePdfKeep  :: Maybe (IORef (Maybe (PdfKey, (PO.PdfFile, Int))))
    -- ^ Quick Look's parsed PDF, kept for its session so turning a page
    -- does not read and parse the file again ('quickLookLoad'); one
    -- document at most, emptied by the driver when the panel closes.
  }

-- | Which parsed PDF 'pePdfKeep' holds: the path, its size, the session.
type PdfKey = (FilePath, Integer, Int)

-- | What reading a PDF's page may cost. The whole-document budget
-- ('PO.fuelDefault', files up to 'PO.maxPdfBytes') is the page view's,
-- where the user asked for the file; a thumbnail is one of hundreds made
-- unasked, and Quick Look a glance.
data PdfLimits = PdfLimits
  { plFileBytes :: !Int   -- ^ Larger files are not read.
  , plDecoded   :: !Int   -- ^ Bytes the streams may decode to.
  , plTokens    :: !Int   -- ^ Content-stream tokens interpreted (an image charges its pixels / 16).
  , plCmds      :: !Int   -- ^ Drawing commands the page may emit ('PR.reMaxCmds').
  }

-- | A thumbnail's: a page of prose draws a few thousand commands, a dense
-- drawing tens of thousands; past these the tile keeps its icon. A 6.8 MB
-- one-page PDF of 400 000 strokes cost 3.6 s and 490 MB per thumbnail with
-- the document budget. Bytes and tokens still admit a scanned page (a
-- 36 MP scan decodes to 108 MB and charges 2.25 M tokens).
thumbPdfLimits :: PdfLimits
thumbPdfLimits = PdfLimits (32 * 1024 * 1024) (128 * 1024 * 1024) 3000000 40000

-- | Quick Look's: a page well beyond any ordinary one, and a file half the
-- page view's size; past these the panel says so (Enter opens the file in
-- the page view, which has the whole budget).
qlPdfLimits :: PdfLimits
qlPdfLimits = PdfLimits (64 * 1024 * 1024) (192 * 1024 * 1024) 4000000 150000

-- | Open an archive (a byte budget for everything read from it) and hand
-- the body its member names and a reader.
newtype ArchiveOpener = ArchiveOpener
  (forall a. Integer -> FilePath -> ([Text] -> (Text -> IO (Either String BS.ByteString)) -> IO a)
             -> IO (Either String a))

-- | A document's text: paragraphs, or a sheet's rows of cells; with facts
-- for the header ("3 sheets", "120 paragraphs").
data DocPreview
  = DocParas ![Text] ![Text]
  | DocTable ![[Text]] ![Text]

------------------------------------------------------------------------------
-- Thumbnails of documents

data TKind = TPdf | TDocx | TEpub | TPackage | TText
  deriving (Eq, Show)

thumbKindOf :: FilePath -> Maybe TKind
thumbKindOf p
  | ext == ".pdf" = Just TPdf
  | ext `elem` [".docx", ".docm", ".dotx", ".dotm"] = Just TDocx
  | ext == ".epub" = Just TEpub
  | ext `elem` packageExts = Just TPackage
  | iconKindFor p False `elem` [IkText, IkMarkdown, IkLicense, IkLog] = Just TText
  | otherwise = Nothing
  where ext = map toLower (takeExtension p)

packageExts :: [String]
packageExts = [ ".odt", ".ott", ".ods", ".ots", ".odp", ".otp", ".odg", ".otg"
              , ".pptx", ".ppsx", ".potx", ".xlsx", ".xlsm" ]

-- | Has this file (by name) a document thumbnail worth asking for? PDFs,
-- Word documents, e-books, OpenDocument and Office packages (their own
-- embedded preview), and prose text files (a mini page). Code keeps its
-- language's icon.
docThumbable :: FilePath -> Bool
docThumbable = maybe False (const True) . thumbKindOf

-- | A document thumbnail that parses and draws a page: the driver runs one
-- at a time ('App.dirUpkeep').
heavyDocThumb :: FilePath -> Bool
heavyDocThumb p = thumbKindOf p `elem` [Just TPdf, Just TDocx]

-- | A document's thumbnail fitting @bw x bh@: a PDF's or Word document's
-- first page (on white, with a thin edge), an e-book's cover, a package's
-- embedded preview, a text file's mini page. Fully evaluated; a 'Left' for
-- everything that has none (the tile keeps its icon).
docThumbnail :: PreviewEnv -> Int -> Int -> FilePath -> IO (Either String Thumb)
docThumbnail env bw bh path = guarded $ case thumbKindOf path of
  Just TPdf -> do
    r <- pdfPageScene env thumbPdfLimits Nothing path 1
    pure (r >>= \(sc, _) -> pageThumb "PDF" sc)
  Just TDocx -> do
    r <- onRegular path (peDocxPage env)
    pure (r >>= pageThumb "DOCX")
  Just TEpub -> fmap (>>= \(nm, bs) -> thumbnailBytes bw bh nm bs) (epubCover env path)
  Just TPackage -> fmap (>>= \(nm, bs) -> thumbnailBytes bw bh nm bs) (packageThumb env path)
  Just TText -> do
    h <- readHeadRegular path maxMiniPageBytes
    pure $ do
      bs <- h
      ls <- maybe (Left "not text") Right (miniPageLines bs)
      px <- maybe (Left "cannot draw the page") Right (renderMiniPage bw bh ls)
      Right (Thumb bw bh px bw bh "text")
  Nothing -> pure (Left "no thumbnail for this kind")
  where
    pageThumb fmt sc = case sceneFitRGBA thumbBudget sc bw bh of
      Just (w, h, px) -> Right (Thumb w h (framePage w h (onWhite px)) w h fmt)
      Nothing -> Left "the page could not be drawn"

-- | Work budget of a thumbnail's page raster (a quarter of the view's).
thumbBudget :: Int
thumbBudget = 25 * 1000 * 1000

-- | The most bytes of a text file read for its mini page.
maxMiniPageBytes :: Int
maxMiniPageBytes = 4096

-- | A text file's mini page lines from its first bytes: the first
-- 'miniPageRows' lines, tabs as four spaces, each at most 80 characters;
-- 'Nothing' for bytes that look binary (a NUL) or hold nothing visible.
miniPageLines :: BS.ByteString -> Maybe [String]
miniPageLines bs = do
  ls <- textPreviewLines miniPageRows bs
  let clean = take 80 . concatMap (\c -> if c == '\t' then "    " else [c]) . T.unpack
      out = map clean ls
  if all (all (== ' ')) out then Nothing else Just out

-- | Which member of an OpenDocument or Office package is its own preview
-- picture: ODF's standard @Thumbnails/thumbnail.png@, else OOXML's
-- @docProps/thumbnail.jpeg@ (or @.jpg@/@.png@; Windows metafiles are not
-- read). Names are matched case-insensitively.
packageThumbMember :: [Text] -> Maybe Text
packageThumbMember names =
  listToMaybe [ n | want <- prefs, n <- names, T.toLower n == want ]
  where prefs = [ "thumbnails/thumbnail.png", "docprops/thumbnail.jpeg"
                , "docprops/thumbnail.jpg", "docprops/thumbnail.png" ]

-- Budget for a preview's archive reads (the bytes read plus what they
-- became): a cover or an embedded preview and a few XML members.
archiveBudget :: Integer
archiveBudget = 64 * 1024 * 1024

-- The most bytes of the first chapter read when looking for a cover there.
maxChapterBytes :: Int
maxChapterBytes = 2 * 1024 * 1024

-- | An e-book's cover picture: its member name and bytes.
epubCover :: PreviewEnv -> FilePath -> IO (Either String (FilePath, BS.ByteString))
epubCover env path = joinE <$> withArchive env path (\_ get -> do
  c <- get containerPath
  case c >>= maybe (Left "no package document") Right . epubOpfPath of
    Left e -> pure (Left e)
    Right opf -> do
      ob <- get opf
      case ob of
        Left e -> pure (Left e)
        Right obs -> do
          let base = T.intercalate "/" (dropLast (T.splitOn "/" opf))
          href <- case epubCoverHref base obs of
            Just h -> pure (Just h)
            Nothing -> case epubSpine base obs of
              (ch : _) -> do
                cb <- get ch
                pure (case cb of
                        Right b | BS.length b <= maxChapterBytes -> firstImageHref ch b
                        _ -> Nothing)
              [] -> pure Nothing
          case href of
            Nothing -> pure (Left "this book has no cover picture")
            Just h -> fmap (\b -> (T.unpack h, b)) <$> get h)
  where dropLast xs = if null xs then [] else init xs

-- | A book's title, when its package document names one.
epubBookTitle :: PreviewEnv -> FilePath -> IO (Maybe Text)
epubBookTitle env path = do
  r <- withArchive env path (\_ get -> do
         c <- get containerPath
         case c >>= maybe (Left "") Right . epubOpfPath of
           Left _ -> pure Nothing
           Right opf -> either (const Nothing) (Just . epubTitle) <$> get opf)
  pure (case r of
          Right (Just t) | not (T.null (T.strip t)) -> Just (T.strip t)
          _ -> Nothing)

-- | A package's embedded preview picture.
packageThumb :: PreviewEnv -> FilePath -> IO (Either String (FilePath, BS.ByteString))
packageThumb env path = joinE <$> withArchive env path (\names get ->
  case packageThumbMember names of
    Nothing -> pure (Left "no embedded preview")
    Just m -> fmap (\b -> (T.unpack m, b)) <$> get m)

withArchive :: PreviewEnv -> FilePath -> ([Text] -> (Text -> IO (Either String BS.ByteString)) -> IO a)
            -> IO (Either String a)
withArchive env path body = case peArchive env of
  ArchiveOpener open -> onRegular path (\p -> open archiveBudget p body)

-- | Hand a loader the file only when it is a regular one (its link
-- followed): a FIFO or a device would block or be consumed.
onRegular :: FilePath -> (FilePath -> IO (Either String a)) -> IO (Either String a)
onRegular path k = do
  t <- regularFile path
  case t of
    Left e -> pure (Left e)
    Right (p, _) -> k p

joinE :: Either String (Either String a) -> Either String a
joinE = either Left id

------------------------------------------------------------------------------
-- Pages

-- | Page @k@ (1-based) of a PDF as a scene, and the number of pages,
-- within the limits: a file over them is not read, and a page that runs
-- out of fuel is a 'Left' (a partial page would look finished). With a
-- session key, the parsed document is taken from and left in
-- 'pePdfKeep', so the next page of the same file in the same session is
-- not parsed again.
pdfPageScene :: PreviewEnv -> PdfLimits -> Maybe Int -> FilePath -> Int -> IO (Either String (Scene, Int))
pdfPageScene env lim session path k = do
  st <- regularFile path
  case st of
    Left e -> pure (Left e)
    Right (_, size) -> do
      let key = fmap (\g -> (path, size, g)) session
      kept <- case (key, pePdfKeep env) of
        (Just kk, Just ref) -> do
          v <- readIORef ref
          pure (case v of
                  Just (k', fl) | k' == kk -> Just fl
                  _ -> Nothing)
        _ -> pure Nothing
      opened <- case kept of
        Just fl -> pure (Right fl)
        Nothing -> do
          -- (a new document: let the previous one go before reading)
          maybe (pure ()) (\ref -> writeIORef ref Nothing) (pePdfKeep env)
          m <- readRegular path (toInteger (plFileBytes lim))
          pure (m >>= PO.openPdfFile (plDecoded lim))
      case opened of
        Left e -> pure (Left e)
        Right fl@(file, left) -> do
          case (key, pePdfKeep env) of
            (Just kk, Just ref) -> writeIORef ref (Just (kk, fl))
            _ -> pure ()
          let pages = PO.collectPages file
              n = length pages
              fuel = PO.fuel0 left (plTokens lim)
          case drop (k - 1) pages of
            [] -> pure (Left (if n == 0 then "this PDF has no pages" else "no such page"))
            (d : _) -> do
              let (needs, fu1) = PR.pageFontNeeds file fuel d
              fonts <- if null needs then pure [] else pePdfFonts env needs
              let renv = PR.defaultRenderEnv { PR.reFonts = \q -> lookup q fonts, PR.reMaxCmds = plCmds lim }
                  (sc, _) = PR.renderPage renv file fu1 d
              _ <- evaluate (length (scCmds sc))
              pure (if PR.pageCutShort sc then Left pageTooComplex else Right (sc, n))

-- | Why a page that ran out of its preview budget has no picture.
pageTooComplex :: String
pageTooComplex = "this page is too complex for a preview"

-- | A scene drawn to fit @bw x bh@ (aspect kept, enlarged as needed; at most
-- 'maxVecRasterPixels'), with a work budget: its size and straight RGBA.
sceneFitRGBA :: Int -> Scene -> Int -> Int -> Maybe (Int, Int, BS.ByteString)
sceneFitRGBA budget sc bw bh = do
  let Rect x0 y0 x1 y1 = scBounds sc
      fin v = if isNaN v || isInfinite v || v <= 0 then 1 else v
      w = fin (x1 - x0); h = fin (y1 - y0)
      k0 = min (fromIntegral (max 1 bw) / w) (fromIntegral (max 1 bh) / h)
      k1 = min k0 (sqrt (fromIntegral maxVecRasterPixels / (w * h)))
      tw = max 1 (min (max 1 bw) (floor (w * k1)))
      th = max 1 (min (max 1 bh) (floor (h * k1)))
      (vw, vh) = vecDims (w, h)
  (img, _) <- rasterVecWith budget sc (0, 0, vw, vh) tw th
  pure (imgW img, imgH img, imageRGBA img)

-- | A page composited onto white (a page with transparent paper would show
-- the terminal's ground through it).
onWhite :: BS.ByteString -> BS.ByteString
onWhite src = BI.unsafeCreate (BS.length src) $ \dst ->
  let n = BS.length src
      go !o | o + 3 >= n = pure ()
            | otherwise = do
                let a = fromIntegral (BU.unsafeIndex src (o + 3)) :: Int
                    mix k = let v = fromIntegral (BU.unsafeIndex src (o + k)) :: Int
                            in fromIntegral ((v * a + 255 * (255 - a) + 127) `div` 255) :: Word8
                pokeByteOff dst o (mix 0); pokeByteOff dst (o + 1) (mix 1)
                pokeByteOff dst (o + 2) (mix 2); pokeByteOff dst (o + 3) (255 :: Word8)
                go (o + 4)
  in go 0

-- | A one-pixel grey edge round a page, so a white page reads as a page on
-- a light background too.
framePage :: Int -> Int -> BS.ByteString -> BS.ByteString
framePage w h src
  | w < 3 || h < 3 || BS.length src < w * h * 4 = src
  | otherwise = BI.unsafeCreate (w * h * 4) $ \dst -> do
      let go !i | i >= w * h * 4 = pure ()
                | otherwise = pokeByteOff dst i (BU.unsafeIndex src i) >> go (i + 1)
      go 0
      let edge x y = do
            let o = (y * w + x) * 4
            pokeByteOff dst o (0xa0 :: Word8); pokeByteOff dst (o + 1) (0xa0 :: Word8)
            pokeByteOff dst (o + 2) (0xa0 :: Word8); pokeByteOff dst (o + 3) (0xff :: Word8)
      mapM_ (\x -> edge x 0 >> edge x (h - 1)) [0 .. w - 1]
      mapM_ (\y -> edge 0 y >> edge (w - 1) y) [0 .. h - 1]

-- | A page's facts for the header: its size in millimetres (PDF points).
pageFacts :: Scene -> [Text]
pageFacts sc =
  let Rect x0 y0 x1 y1 = scBounds sc
      mm v = round (v * 25.4 / 72) :: Int
      w = mm (x1 - x0); h = mm (y1 - y0)
  in [ T.pack (show w ++ " \x00d7 " ++ show h ++ " mm") | w > 0, h > 0 ]

------------------------------------------------------------------------------
-- Quick Look

-- | Make what Quick Look shows for a request: the body, the facts, and the
-- picture's RGBA when the body is a picture or a card. Never throws a
-- synchronous exception (a failure is a 'QBError' the panel shows).
quickLookLoad :: PreviewEnv -> QLWant -> IO (QLResult, Maybe BS.ByteString)
quickLookLoad env w = do
  -- one stat, as the listing reads it ('listStat', links followed), and
  -- the date as the status bar and the details list write it
  st <- trySync (listStat path)
  let size = case st of
        Right (Just (False, n, _)) -> Just n
        _ -> Nothing
  mtime <- case st of
    Right (Just (_, _, t)) -> do
      tz <- either (const 0) timeZoneMinutes <$> trySync (getTimeZone t)
      pure (Just (T.pack (fmtModifiedFull tz t)))
    _ -> pure Nothing
  -- made and fully evaluated inside the guard: a failure while forcing
  -- the answer is the panel's message, never the job's exception
  r <- trySync $ do
    x@(b, facts, _, px) <- body size
    _ <- evaluate (sum (map T.length facts) + maybe 0 BS.length px)
    _ <- evaluate (forceBody b)
    pure x
  let (b, facts, pages, px) = case r of
        Right x -> x
        Left e -> (QBError (T.pack ("Cannot preview this file: " ++ friendlyIOError e)), [], Nothing, Nothing)
  pure (QLResult w b facts mtime size pages, px)
  where
    path = qwPath w
    (bwPx, bhPx) = qwBoxPx w
    (cellsW, cellsH) = qwCells w
    body size = case qwKind w of
      QKFolder -> folderBody
      QKImage -> imageBody
      QKPdf -> pdfBody
      QKDocx -> do
        r <- onRegular path (peDocxPage env)
        case r >>= \sc -> maybe (Left "the page could not be drawn") (\x -> Right (x, sc)) (sceneFitRGBA pageBudget sc bwPx bhPx) of
          Right ((pw, ph, px), sc) ->
            pure (QBPicture pw ph, ["Word document", "page 1"] ++ pageFacts sc, Nothing, Just (onWhite px))
          Left _ -> docBody ["Word document"]
      QKBook -> do
        c <- epubCover env path
        title <- epubBookTitle env path
        let tf = maybe [] (\t -> ["\x201c" <> T.take 80 t <> "\x201d"]) title
        case c >>= \(nm, bs) -> thumbnailBytes bwPx bhPx nm bs of
          Right th -> pure (QBPicture (thW th) (thH th), ["E-book"] ++ tf ++ ["cover"], Nothing, Just (thRGBA th))
          Left _ -> docBody (["E-book"] ++ tf)
      QKDoc -> docBody []
      QKSheet -> docBody []
      QKPackage -> do
        c <- packageThumb env path
        case c >>= \(nm, bs) -> thumbnailBytes bwPx bhPx nm bs of
          Right th -> pure ( QBPicture (thW th) (thH th)
                           , [T.pack (iconLabel (qwIkind w)), "embedded preview"], Nothing, Just (thRGBA th) )
          Left _ -> card ["No preview in this file"] size
      QKText -> sniffed size textBody
      QKOther -> sniffed size (card [] size)
    -- A file whose bytes say picture or PDF is shown as one, whatever its name.
    sniffed size orElse = do
      h <- readHeadRegular path 1024
      case h of
        Right hd | Just _ <- sniffImage hd -> imageBody
                 | PO.sniffPdf hd -> pdfBody
                 | sniffSvg hd -> imageBody
        Left e | isDirLike e -> card [T.pack e] size
        _ -> orElse
    isDirLike e = e == "not a regular file"
    imageBody = do
      r <- thumbnailFile bwPx bhPx path
      case r of
        Right th -> pure ( QBPicture (thW th) (thH th)
                         , [T.pack (thFormat th), dims (thSrcW th) (thSrcH th)], Nothing, Just (thRGBA th) )
        Left e -> pure (QBError ("Cannot show this picture: " <> T.pack e), [], Nothing, Nothing)
    pdfBody = do
      r <- pdfPageScene env qlPdfLimits (Just (qwGen w)) path (qwPage w)
      case r of
        Left e | e == pageTooComplex ->
                   pure (QBError "This page is too complex for a preview. Enter opens the file.", ["PDF"], Nothing, Nothing)
               | otherwise -> pure (QBError ("Cannot show this PDF: " <> T.pack e), ["PDF"], Nothing, Nothing)
        Right (sc, n) -> case sceneFitRGBA pageBudget sc bwPx bhPx of
          Nothing -> pure (QBError "The page could not be drawn", ["PDF", plural n "page"], Just n, Nothing)
          Just (pw, ph, px) ->
            pure (QBPicture pw ph, ["PDF", plural n "page"] ++ pageFacts sc, Just n, Just (onWhite px))
    textBody = do
      h <- readHeadRegular path maxQLTextBytes
      case h of
        Left e -> pure (QBError ("Cannot read this file: " <> T.pack e), [], Nothing, Nothing)
        Right bs -> case textPreviewLines maxQLLines bs of
          Nothing -> card ["Binary file"] (Just (toInteger (BS.length bs)))
          Just ls -> do
            let lang = langForPath (Just path)
                lines' = case lang of
                  Just lg -> highlight lg ls
                  Nothing -> [ QLLine l [] | l <- take (max 1 cellsH) (concatMap (hardWrap (max 1 cellsW) . expandTabs) ls) ]
                facts = [T.pack (iconLabel (qwIkind w))]
                        ++ [ "first " <> fmtBytes (toInteger maxQLTextBytes) | BS.length bs >= maxQLTextBytes ]
            pure (QBText lines', facts, Nothing, Nothing)
    highlight lg ls =
      let go _ [] = []
          go s (l : rest) = let (runs, s') = lexLineRuns lg s l in QLLine l runs : go s' rest
      in take (max 1 cellsH) (go initialState ls)
    docBody extra = do
      r <- onRegular path (peDocText env)
      case r of
        Left e -> pure (QBError ("Cannot read this document: " <> T.pack e), extra, Nothing, Nothing)
        Right (DocParas ps facts) ->
          pure (QBText [ QLLine l [] | l <- wrapPreview (max 1 cellsW) (max 1 cellsH) ps ], extra ++ facts, Nothing, Nothing)
        Right (DocTable rows facts) ->
          pure (QBText [ QLLine l [] | l <- take (max 1 cellsH) (tableLines (max 1 cellsW) rows) ], extra ++ facts, Nothing, Nothing)
    folderBody = do
      r <- trySync (folderSummary path)
      case r of
        Left e -> card ["Cannot read this folder", T.pack (friendlyIOError e)] Nothing
        Right (nd, nf, bytes, cut) -> do
          let counts = plural nd "folder" <> ", " <> plural nf "file" <> (if cut then " (at least)" else "")
              total = fmtBytes bytes <> " in the files directly inside"
          (b, _, _, px) <- card [counts, total] Nothing
          pure (b, [counts, fmtBytes bytes], Nothing, px)
    card ls _ = do
      let (cw, ch) = qwCellPx w
          ipx = min (qlCardIconPxFor (cellsW, cellsH) (cw, ch) (length ls)) (min bwPx bhPx)
          img = if ipx >= 16 then iconImage (qwIkind w) ipx ipx else Nothing
          kindLine = T.pack (iconLabel (qwIkind w))
      pure $ case img of
        Just im -> (QBCard (imgW im) (imgH im) ls, [kindLine], Nothing, Just (imageRGBA im))
        Nothing -> (QBCard 0 0 ls, [kindLine], Nothing, Nothing)
    dims a b = T.pack (show a ++ " \x00d7 " ++ show b)
    plural n s = T.pack (show n ++ " " ++ s ++ (if n == 1 then "" else "s"))
    expandTabs t = T.concatMap (\c -> if c == '\t' then "    " else T.singleton c) t
    forceBody b = case b of
      QBPicture a c -> a + c
      QBText ls -> sum [ T.length t + length rs | QLLine t rs <- ls ]
      QBCard a c ls -> a + c + sum (map T.length ls)
      QBError t -> T.length t

-- | Work budget of a Quick Look page raster: the interactive view's.
pageBudget :: Int
pageBudget = 100 * 1000 * 1000

-- | What is directly inside a folder: folders, files, the files' bytes,
-- and whether the count stopped at 'maxDirEntries'. Counted as the folder
-- view lists it (one 'listStat' per entry, links followed: a link to a
-- folder is a folder, one that dangles a file of unknown size), so going
-- in shows the same counts once hidden files are shown (they count here).
folderSummary :: FilePath -> IO (Int, Int, Integer, Bool)
folderSummary dir = do
  names <- listDirectory dir
  let cut = length (take (maxDirEntries + 1) names) > maxDirEntries
  sts <- forM (take maxDirEntries names) (\n -> listStat (dir </> n))
  let nd = length [ () | Just (True, _, _) <- sts ]
      files = [ s | Just (False, s, _) <- sts ]
      nDangling = length [ () | Nothing <- sts ]
  pure (nd, length files + nDangling, sum files, cut)

-- | A sheet's first rows as text: each column as wide as its widest cell
-- (at most 24 cells), two spaces between, each line cut to @w@.
tableLines :: Int -> [[Text]] -> [Text]
tableLines w rows =
  let ncol = maximum (0 : map length rows)
      cellW c = minimum [24, maximum (1 : [ strCells (T.unpack x) | r <- rows, x <- take 1 (drop c r) ])]
      widths = map cellW [0 .. ncol - 1]
      pad k x = let s = takeCells k (T.unpack (T.map (\c -> if c == '\n' || c == '\t' then ' ' else c) x))
                in s ++ replicate (k - strCells s) ' '
      line r = T.pack (takeCells w (concat [ pad k x ++ "  " | (k, x) <- zip widths (r ++ repeat "") ]))
  in map (T.stripEnd . line) rows

-- | A line cut into pieces of @w@ cells (a hard wrap; wide characters are
-- never split).
hardWrap :: Int -> Text -> [Text]
hardWrap w t
  | T.null t = [""]
  | otherwise = go (T.unpack t)
  where
    go [] = []
    go s = let a = takeCells (max 1 w) s
               a' = if null a then take 1 s else a
           in T.pack a' : go (drop (length a') s)

------------------------------------------------------------------------------
-- Files

-- | Follow a final symbolic link and insist on a regular file: its path
-- and size.
regularFile :: FilePath -> IO (Either String (FilePath, Integer))
regularFile path = do
  st <- statEntry path
  case st of
    Just (EntryFile n) -> pure (Right (path, n))
    Just EntryOther -> do
      real <- canonicalizePath path
      st' <- if real == path then pure st else statEntry real
      pure (case st' of
              Just (EntryFile n) -> Right (real, n)
              _ -> Left "not a regular file")
    Just EntryDir -> pure (Left "not a regular file")
    Nothing -> pure (Left "no such file")

-- | The first @n@ bytes of a regular file.
readHeadRegular :: FilePath -> Int -> IO (Either String BS.ByteString)
readHeadRegular path n = do
  r <- trySync $ do
    t <- regularFile path
    case t of
      Left e -> pure (Left e)
      Right (p, _) -> Right <$> withBinaryFile p ReadMode (\h -> BS.hGet h n)
  pure (either (Left . friendlyIOError) id r)

-- | A whole regular file of at most @cap@ bytes.
readRegular :: FilePath -> Integer -> IO (Either String BS.ByteString)
readRegular path cap = do
  r <- trySync $ do
    t <- regularFile path
    case t of
      Left e -> pure (Left e)
      Right (p, _) -> withBinaryFile p ReadMode $ \h -> do
        n <- hFileSize h
        if n > cap then pure (Left "too large to preview")
        else Right <$> BS.hGet h (fromIntegral n)
  pure (either (Left . friendlyIOError) id r)

-- | Run, and fully evaluate, a thumbnail: a synchronous exception is a
-- 'Left'; asynchronous ones propagate.
guarded :: IO (Either String Thumb) -> IO (Either String Thumb)
guarded act = do
  r <- trySync (act >>= \x -> case x of
                  Right t -> evaluate (BS.length (thRGBA t) + thW t + thSrcW t + length (thFormat t)) >> pure x
                  Left e -> evaluate (length e) >> pure x)
  pure (either (Left . friendlyIOError) id r)

-- | What went wrong, said for the panel: the kind of failure, never the
-- exception's text (which names the full path and the system call).
friendlyIOError :: SomeException -> String
friendlyIOError e = case fromException e of
  Just ioe
    | isDoesNotExistError ioe -> "the file is no longer there"
    | isPermissionError ioe -> "permission denied"
    | isAlreadyInUseError ioe -> "the file is in use"
    | isFullError ioe -> "the disk is full"
    | isEOFError ioe -> "the file ended early"
    | otherwise -> "it could not be read"
  Nothing -> "it could not be read"

trySync :: IO a -> IO (Either SomeException a)
trySync act = do
  r <- try act
  case r of
    Left e | Just (_ :: SomeAsyncException) <- fromException e -> throwIO e
    _ -> pure r
