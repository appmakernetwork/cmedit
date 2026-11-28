-- | A readable summary of what "Cmedit.DocxParse" makes of a @.docx@ (plan
-- 0043, workstream A): sections, block counts, run property variety, the
-- faces the document needs ('docFaceNeeds'), objects, notes and the
-- parser's own notes, plus the parse time. For inspecting parses while
-- working on the layout, drawing and driver workstreams, and for the
-- parse-time measurements in the workstream report.
--
-- Build (from the repository root; scratch outside /tmp):
--
-- > W=~/.cache/cmedit-work/docxdump
-- > ghc --make -O2 docs/plans/bench/docx/DocxDump.hs -isrc -iplatform/posix \
-- >     cbits/cmedit_term.c -outputdir $W -o $W/docxdump
--
-- Run:
--
-- > docxdump FILE.docx...          summary of each
-- > docxdump --text FILE.docx      the body's plain text as the model has it
-- > docxdump --time N FILE.docx    parse N times and report the median
--
-- It reads the archive the way the driver does: 'docxPartsToRead' in order,
-- each member under 'Cmedit.Zip.maxMemberBytes', all of them under
-- 'maxDocXmlBytes'. It never prints document text unless asked to.
{-# LANGUAGE OverloadedStrings #-}
module Main (main) where

import Control.Exception (evaluate)
import Control.Monad (forM, forM_)
import qualified Data.ByteString as BS
import Data.Foldable (toList)
import qualified Data.IntMap.Strict as IM
import Data.List (sort)
import qualified Data.Map.Strict as M
import qualified Data.Text as T
import qualified Data.Text.IO as TIO
import GHC.Clock (getMonotonicTime)
import System.Environment (getArgs)
import System.IO (hPutStrLn, stderr)
import Text.Printf (printf)

import Cmedit.DocModel
import Cmedit.DocxParse
import Cmedit.TextShape (FaceKey(..), docFaceNeeds)
import qualified Cmedit.Zip as Z

main :: IO ()
main = do
  args <- getArgs
  case args of
    ("--text" : fs) -> forM_ fs $ \f -> withModel f (\_ dm _ -> TIO.putStr (bodyText dm))
    ("--time" : n : fs) -> forM_ fs (timeFile (max 1 (read n)))
    [] -> hPutStrLn stderr "usage: docxdump [--text | --time N] FILE.docx..."
    fs -> forM_ fs $ \f -> withModel f summary

withModel :: FilePath -> (FilePath -> DocModel -> Double -> IO ()) -> IO ()
withModel f k = do
  r <- loadPackage f
  case r of
    Left e -> hPutStrLn stderr (f ++ ": " ++ e)
    Right pkg -> do
      t0 <- getMonotonicTime
      dm <- evaluate (parseDocx pkg)
      _ <- evaluate (forceDocModel dm)
      t1 <- getMonotonicTime
      k f dm ((t1 - t0) * 1000)

timeFile :: Int -> FilePath -> IO ()
timeFile n f = do
  r <- loadPackage f
  case r of
    Left e -> hPutStrLn stderr (f ++ ": " ++ e)
    Right pkg -> do
      ts <- forM [1 .. n] $ \i -> do
        -- A package that differs per iteration (in a way the parse never
        -- sees), so the optimiser cannot share one parse across the loop.
        let pkgI = pkg { pkgRead = \nm -> if i < 0 then Nothing else pkgRead pkg nm }
        t0 <- getMonotonicTime
        dm <- evaluate (parseDocx pkgI)
        _ <- evaluate (forceDocModel dm)
        t1 <- getMonotonicTime
        pure ((t1 - t0) * 1000)
      let s = sort ts
      printf "%s: parse median %.2f ms, min %.2f ms, max %.2f ms (%d runs)\n"
        f (s !! (n `div` 2)) (head s) (last s) n

-- The archive read as the driver reads it.
loadPackage :: FilePath -> IO (Either String Package)
loadPackage path = do
  bs <- BS.readFile path
  let size = BS.length bs
      tailN = min size Z.eocdSearchBytes
  pure $ do
    ec <- Z.findEocd (BS.drop (size - tailN) bs) (toInteger (size - tailN))
    let cd = BS.take (fromInteger (Z.ecCdSize ec)) (BS.drop (fromInteger (Z.ecCdOff ec)) bs)
    entries <- Z.parseCentral (Z.ecPrefix ec) cd
    let names = map Z.zeName entries
        member e = do
          let off = fromInteger (Z.zeOffset e)
          doff <- Z.localDataOffset (BS.take Z.localHeaderBytes (BS.drop off bs))
          Z.memberBytes e (BS.take (fromInteger (Z.zePacked e)) (BS.drop (off + doff) bs))
        byName = M.fromList [ (Z.zeName e, e) | e <- reverse entries ]
        go _ [] acc = acc
        go total (nm : rest) acc = case M.lookup nm byName of
          Nothing -> go total rest acc
          Just e -> case member e of
            Right b | total + BS.length b <= maxDocXmlBytes -> go (total + BS.length b) rest (M.insert nm b acc)
                    | otherwise -> acc
            Left _ -> go total rest acc
        got = go 0 (docxPartsToRead names) M.empty
    Right (Package names (`M.lookup` got))

summary :: FilePath -> DocModel -> Double -> IO ()
summary f dm ms = do
  printf "== %s\n" f
  printf "parse %.2f ms; estimate %d KiB; %d canonical paragraphs\n" ms (dmEstBytes dm `div` 1024) (dmParCount dm)
  let st = dmSettings dm
  printf "settings: compat %d, default tab %.1f pt, even/odd %s, split break+mark %s\n"
    (setCompatMode st) (twip64ToPt (setDefaultTab st)) (show (setEvenAndOdd st)) (show (setSplitPgBreakAndParaMark st))
  printf "theme: %s / %s\n" (T.unpack (thMajorLatin (dmTheme dm))) (T.unpack (thMinorLatin (dmTheme dm)))
  printf "sections: %d\n" (length (dmSections dm))
  forM_ (zip [0 :: Int ..] (toList (dmSections dm))) $ \(i, s) -> do
    let sp = secProps s
        hf = spHdrFtr sp
    printf "  %d: blocks %d+%d, %.0fx%.0f pt, margins %.0f/%.0f/%.0f/%.0f, %d col(s), %s, hdr %s ftr %s%s, endnotes %d\n"
      i (secStart s) (secCount s) (twip64ToPt (spPageW sp)) (twip64ToPt (spPageH sp))
      (twip64ToPt (spMarT sp)) (twip64ToPt (spMarR sp)) (twip64ToPt (spMarB sp)) (twip64ToPt (spMarL sp))
      (length (spCols sp)) (show (spBreak sp))
      (show [hfHdrDefault hf, hfHdrFirst hf, hfHdrEven hf]) (show [hfFtrDefault hf, hfFtrFirst hf, hfFtrEven hf])
      (if spTitlePg sp then ", title page" else "" :: String) (length (secEndnotes s))
  let c = countBlocks (dmBlocks dm)
  printf "body: %d paragraphs (%d listed), %d tables (%d nested, deepest %d), %d cells, %d runs, %d chars, %d floats\n"
    (cPars c) (cLists c) (cTables c) (cNested c) (cDepth c) (cCells c) (cRuns c) (cChars c) (cFloats c)
  printf "stories: %d headers/footers, %d footnotes, %d endnotes\n"
    (IM.size (dmHdrFtrs dm)) (IM.size (dmFootnotes dm)) (IM.size (dmEndnotes dm))
  let runs = foldDoc (Visit { vRun = \m rp t -> if T.null t then m else M.insertWith (+) (styleKey rp) (1 :: Int) m
                            , vObj = \m _ -> m }) M.empty dm
  printf "run styles: %d distinct (font, size, bold, italic)\n" (M.size runs)
  forM_ (take 12 (reverse (sort [ (n, k) | (k, n) <- M.toList runs ]))) $ \(n, k) ->
    printf "  %5d  %s\n" n k
  let faces = docFaceNeeds dm
  printf "faces needed: %d\n" (length faces)
  forM_ faces $ \(k, needs) ->
    printf "  %s%s%s  %s\n" (T.unpack (fkFamily k)) (if fkBold k then " bold" else "" :: String)
      (if fkItalic k then " italic" else "" :: String) (show needs)
  let objs = foldDoc (Visit { vRun = \m _ _ -> m, vObj = \m o -> M.insertWith (+) (objKind o) (1 :: Int) m }) M.empty dm
  printf "objects: %s\n" (show (M.toList objs))
  printf "embedded fonts: %d; font table: %d\n" (length (dmEmbedded dm)) (length (dmFonts dm))
  printf "notes (%d):\n" (length (dmNotes dm))
  forM_ (dmNotes dm) (printf "  - %s\n")

styleKey :: RunProps -> String
styleKey rp = printf "%s %.1fpt%s%s" (T.unpack (rfAscii (rpFonts rp))) (fromIntegral (rpSizeHp rp) / 2 :: Double)
                (if rpBold rp then " bold" else "" :: String) (if rpItalic rp then " italic" else "" :: String)

objKind :: Object -> String
objKind o = case o of
  ObjImage r -> case imKind r of
    ImgSvg -> "svg picture"
    ImgRaster -> "picture"
  ObjDrawing _ -> "drawing"
  ObjChart _ -> "chart"
  ObjMath _ -> "equation"
  ObjPlaceholder l -> "placeholder: " ++ T.unpack l

data Counts = Counts
  { cPars, cLists, cTables, cNested, cDepth, cCells, cRuns, cChars, cFloats :: !Int }

countBlocks :: Foldable f => f Block -> Counts
countBlocks = foldl (go 0) (Counts 0 0 0 0 0 0 0 0 0)
  where
    go :: Int -> Counts -> Block -> Counts
    go d c b = case b of
      BPar p ->
        let rs = [ t | IRun _ t <- toList (parInlines p) ]
        in c { cPars = cPars c + 1, cLists = cLists c + maybe 0 (const 1) (parList p)
             , cRuns = cRuns c + length rs, cChars = cChars c + sum (map T.length rs)
             , cFloats = cFloats c + length (parFloats p) }
      BTable t ->
        let c1 = c { cTables = cTables c + 1, cNested = cNested c + (if d > 0 then 1 else 0)
                   , cDepth = max (cDepth c) (d + 1) }
            cells = [ cell | r <- toList (tblRows t), cell <- toList (rowCells r) ]
        in foldl (\acc cell -> foldl (go (d + 1)) acc { cCells = cCells acc + 1 } (cellBlocks cell)) c1 cells

bodyText :: DocModel -> T.Text
bodyText dm = T.concat (map block (toList (dmBlocks dm)))
  where
    block b = case b of
      BPar p -> T.concat (map inl (toList (parInlines p))) <> "\n"
      BTable t -> T.concat [ T.intercalate "\t" [ T.strip (T.concat (map block (toList (cellBlocks c)))) | c <- toList (rowCells r) ] <> "\n"
                           | r <- toList (tblRows t) ]
    inl i = case i of
      IRun _ t -> t
      ITab _ -> "\t"
      IBreak _ _ -> "\n"
      IField _ _ _ t -> t
      _ -> T.empty
