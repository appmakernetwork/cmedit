{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case -funfolding-use-threshold=20 #-}
-- | The Terminal Activity report (plan 0046 §7): what is running in each
-- terminal and what ran before, as a Markdown document.
--
-- The hub shows it like the manual, as an ordinary read-only document that
-- it regenerates about once a second, so find, selection, copy, Save As and
-- word wrap work on it. It is laid out for the Markdown lexer
-- ("Cmedit.Syntax"): headings, a quote line (dimmed) above each table as
-- its column titles, command lines and sparklines in code spans, the live
-- figures in bold. Tables are aligned with spaces, measured in cells
-- ("Cmedit.Width"), and no line is wider than 'reportWidth'.
--
-- Every line of a command starts with a status glyph and @#\<crId\>@;
-- 'reportRunAt' reads the id back. Ids are per terminal, so 'reportLocate'
-- also says which terminal's section a line is in.
--
-- Pure and deterministic: the same arguments give the same text.
module Cmedit.TermReport
  ( ReportTerm(..)
  , renderReport
  , reportRunAt
  , reportCsv
    -- * Beyond the contract
  , renderReportTz
  , reportLocate
  , reportTitle
  , reportPath
  , reportWidth
  , reportMaxRecent
  ) where

import Data.Char (isDigit)
import Data.Foldable (foldl', toList)
import Data.List (intercalate, maximumBy)
import Data.Ord (comparing)
import Data.Text (Text)
import qualified Data.Text as T
import Numeric (showFFloat)

import Cmedit.TermStats
import Cmedit.TermTypes
import Cmedit.Width (dropCellsEnd, fitCells, isControlChar, strCells, takeCells)

data ReportTerm = ReportTerm
  { rtName  :: !Text
  , rtCwd   :: !Text
  , rtShell :: !Text
  , rtAlive :: !Bool
  , rtStats :: !TermStats
  }

-- | The tab title of the report.
reportTitle :: Text
reportTitle = "Terminal Activity"

-- | The report's pseudo-path (compare 'Cmedit.Manual.manualPath'): the
-- scheme cannot collide with a real path and @.md@ picks the Markdown lexer.
reportPath :: FilePath
reportPath = "cmedit://Terminal Activity.md"

-- | No line of the report is wider than this many cells.
reportWidth :: Int
reportWidth = 100

-- | Finished commands listed per terminal (the CSV export has all of them).
reportMaxRecent :: Int
reportMaxRecent = 40

-- Rows of the process table and of the programs table.
maxProcRows, maxProgRows :: Int
maxProcRows = 24
maxProgRows = 12

-- | The report with times of day in UTC: monotonic now, wall now, bytes of
-- RAM (0 when unknown), the terminals.
renderReport :: Double -> Double -> Int -> [ReportTerm] -> Text
renderReport = render Nothing

-- | The report with times of day in local time: the first argument is the
-- zone's offset from UTC in seconds (east positive).
renderReportTz :: Int -> Double -> Double -> Int -> [ReportTerm] -> Text
renderReportTz = render . Just

------------------------------------------------------------------------------
-- Cells

cut :: Int -> String -> String
cut w s
  | strCells s <= w = s
  | w <= 1          = takeCells w s
  | otherwise       = takeCells (w - 1) s ++ "\x2026"

-- Left-aligned, exactly w cells.
col :: Int -> String -> String
col w = fitCells w . cut w

-- Right-aligned, exactly w cells.
colR :: Int -> String -> String
colR w s = let s' = cut w s in replicate (w - strCells s') ' ' ++ s'

-- The end of a path, in at most w cells.
cutPath :: Int -> String -> String
cutPath w s
  | strCells s <= w = s
  | otherwise       = "\x2026" ++ dropCellsEnd (w - 1) s

-- One line, nothing the lexer or a terminal would act on.
clean :: Text -> String
clean = map fix . T.unpack
  where fix c | isControlChar c || c == '\t' = ' '
              | c == '`'                     = '\''
              | otherwise                    = c

-- A code span of at most w cells.
code :: Int -> Text -> String
code w t = "`" ++ cut (max 1 (w - 2)) (if T.null (T.strip t) then "(unknown)" else clean t) ++ "`"

bold :: String -> String
bold s = "**" ++ s ++ "**"

bytes :: Int -> String
bytes = T.unpack . fmtBytes

dur :: Double -> String
dur = T.unpack . fmtDuration

dash :: String
dash = "\x2013"

pct :: Double -> String
pct p = show (round (max 0 p) :: Int) ++ "%"

pct1 :: Double -> String
pct1 p | p >= 999.95 = show (round p :: Int)
       | otherwise   = showFFloat (Just 1) (max 0 p) ""

two :: Int -> String
two n = if n < 10 then '0' : show n else show n

-- HH:MM:SS of a POSIX time, in the zone given (UTC without one).
clock :: Maybe Int -> Double -> String
clock tz wall =
  let s = (floor wall + maybe 0 id tz) `mod` 86400 :: Int
  in two (s `div` 3600) ++ ":" ++ two (s `mod` 3600 `div` 60) ++ ":" ++ two (s `mod` 60)

-- ISO 8601, UTC.
iso :: Double -> String
iso wall =
  let secs = floor wall :: Integer
      (days, s) = secs `divMod` 86400
      -- civil date from days since 1970-01-01 (Gregorian, proleptic)
      z   = days + 719468
      era = z `div` 146097
      doe = z - era * 146097
      yoe = (doe - doe `div` 1460 + doe `div` 36524 - doe `div` 146096) `div` 365
      doy = doe - (365 * yoe + yoe `div` 4 - yoe `div` 100)
      mp  = (5 * doy + 2) `div` 153
      d   = doy - (153 * mp + 2) `div` 5 + 1
      m   = if mp < 10 then mp + 3 else mp - 9
      y   = yoe + era * 400 + (if m <= 2 then 1 else 0)
      t2 n = two (fromInteger n)
      y4  = let str = show y in replicate (4 - length str) '0' ++ str
  in y4 ++ "-" ++ t2 m ++ "-" ++ t2 d ++ "T" ++ t2 (s `div` 3600) ++ ":" ++ t2 (s `mod` 3600 `div` 60)
       ++ ":" ++ t2 (s `mod` 60) ++ "Z"

------------------------------------------------------------------------------
-- Commands

-- (glyph, text) of an exit status: 128 + n is signal n, as shells report it.
exitCells :: Maybe Int -> (String, String)
exitCells Nothing  = ("\x00b7", "?")
exitCells (Just 0) = ("\x2713", "0")
exitCells (Just n)
  | Just name <- lookup n signals = ("\x26a1", name)
  | otherwise                     = ("\x2717", show n)
  where signals = [ (129, "HUP"), (130, "INT"), (131, "QUIT"), (134, "ABRT"), (137, "KILL")
                  , (139, "SEGV"), (141, "PIPE"), (143, "TERM") ]

runningGlyph :: String
runningGlyph = "\x25cf"

wallOf :: Double -> CmdRun -> Double
wallOf mono r = max 0 (maybe mono id (crEnd r) - crStart r)

idCell :: Int -> CmdRun -> String
idCell w r = col w ('#' : show (crId r))

-- The glyph and id that start every line of a command.
lead :: Int -> String -> CmdRun -> String
lead w glyph r = col 2 glyph ++ " " ++ idCell w r

spark :: Int -> [Int] -> String
spark w = T.unpack . sparkline w

------------------------------------------------------------------------------
-- The document

render :: Maybe Int -> Double -> Double -> Int -> [ReportTerm] -> Text
render tz mono wall ram terms = T.pack (intercalate "\n" (map (cut reportWidth) ls) ++ "\n")
  where
    ls = [ "# " ++ T.unpack reportTitle, "", summary, "" ]
         ++ (if null terms
               then [ "No terminal is open \x2014 open one with File > Open Terminal Panel.", "" ]
               else concatMap (termSection tz mono) terms)
         ++ [ "---"
            , "`Enter` jump to output \x00b7 `r` rerun \x00b7 `c` copy command \x00b7 "
                ++ "`k` interrupt (`K` kill) \x00b7 `e` export CSV" ]
    nTerm   = length terms
    running = length (filter (statsBusy . rtStats) terms)
    rss     = sum (map (termRss . rtStats) terms)
    summary = intercalate " \x00b7 " $
      [ bold (plural nTerm "terminal")
      , if running > 0 then bold (show running ++ " running") else "idle"
      , bold (bytes rss) ++ " resident"
          ++ (if ram > 0 then " (" ++ pct1 (fromIntegral rss / fromIntegral ram * 100) ++ "% of "
                                ++ bytes ram ++ ")" else "")
      , "updated " ++ clock tz wall ++ maybe " UTC" (const "") tz ]

plural :: Int -> String -> String
plural n w = show n ++ " " ++ w ++ (if n == 1 then "" else "s")

-- Resident bytes of everything in the terminal, the shell included.
termRss :: TermStats -> Int
termRss st = maybe 0 (psRss . lpSample) (statsShell st) + sum (map (psRss . lpSample) (statsLive st))

termSection :: Maybe Int -> Double -> ReportTerm -> [String]
termSection tz mono rt =
  let st      = rtStats rt
      runs    = statsRuns st
      cur     = statsCurrent st
      live    = statsLive st
      idW     = max 4 (1 + length (show (maximum (0 : map crId (maybe [] pure cur ++ runs)))))
      shellNm = clean (T.takeWhileEnd (/= '/') (rtShell rt))
      headL   = "## " ++ cut 40 (clean (rtName rt)) ++ (if null shellNm then "" else " \x00b7 " ++ cut 16 shellNm)
      tailL   = if rtAlive rt then "" else " \x00b7 exited"
      cwd     = clean (rtCwd rt)
      heading = headL
                  ++ (if null cwd then ""
                      else " \x00b7 " ++ cutPath (reportWidth - strCells headL - strCells tailL - 3) cwd)
                  ++ tailL
      info    = intercalate " \x00b7 " $
                  [ "shell pid " ++ show (psPid (lpSample sh)) ++ " \x00b7 " ++ bytes (psRss (lpSample sh))
                      ++ " \x00b7 up " ++ dur (lpAge sh)
                  | Just sh <- [statsShell st] ]
                  ++ [ plural (statsFinished st) "command" ++ " finished" ]
      empty   = null runs && cur == Nothing && null live
  in [ heading, "", info, "" ]
     ++ (if empty
           then [ if rtAlive rt
                    then "No commands yet \x2014 run something in the terminal (View > Terminal)."
                    else "The shell has exited and no command ran."
                , "" ]
           else runningSection tz mono rt cur live idW
                  ++ recentSection tz mono runs idW
                  ++ heaviestSection mono runs idW
                  ++ programsSection st)

runningSection :: Maybe Int -> Double -> ReportTerm -> Maybe CmdRun -> [LiveProc] -> Int -> [String]
runningSection tz mono rt cur live idW =
  [ "### Running now", "" ] ++ body ++ procTable ++ [ "" ]
  where
    rssNow = sum (map (psRss . lpSample) live)
    cpuNow = sum (map lpCpuPct live)
    body = case cur of
      Nothing
        | not (rtAlive rt) -> [ "The shell has exited." ]
        | null live        -> [ "Idle \x2014 the shell is at its prompt." ]
        | otherwise        -> [ "Idle \x2014 the shell is at its prompt. Still running in the background:", "" ]
      Just r ->
        let has = not (null (crProcs r))
            num s = if has then s else dash
            leadW = strCells (lead idW runningGlyph r) + 2
        in [ lead idW runningGlyph r ++ "  " ++ code (reportWidth - leadW) (crCmd r)
           , ""
           , "   " ++ col 9 "elapsed" ++ col 13 (bold (dur (wallOf mono r)))
               ++ "since " ++ clock tz (crStartWall r) ++ " \x00b7 " ++ plural (crSamples r) "sample"
               ++ (if crExact r then "" else " \x00b7 no shell integration, times are estimates")
               ++ (if crExact r && not (crTrusted r) && not (T.null (crCmd r))
                     then " \x00b7 command line unverified" else "")
           , "   " ++ col 9 "memory" ++ col 13 (bold (num (bytes rssNow)))
               ++ "now \x00b7 " ++ colR 7 (num (bytes (crPeakRss r))) ++ " peak \x00b7 "
               ++ colR 7 (num (bytes (crAvgRss r))) ++ " average   "
               ++ "`" ++ spark 28 (toList (crRssSpark r)) ++ "`"
           , "   " ++ col 9 "cpu" ++ col 13 (bold (num (pct cpuNow)))
               ++ "now \x00b7 " ++ colR 7 (num (pct (crPeakCpu r))) ++ " peak \x00b7 "
               ++ colR 7 (num (dur (crCpuSecs r))) ++ " CPU time  "
               ++ "`" ++ spark 28 (toList (crCpuSpark r)) ++ "`"
           ] ++ [ "" | not (null live) ]
    procTable
      | null live = []
      | otherwise =
          [ "> " ++ procRow "pid" "program" "s" "cpu%" "rss" "peak" "age" "thr" "read" "write" ]
          ++ [ "  " ++ procRow (show (psPid p)) (replicate (2 * min 6 (lpDepth lp)) ' ' ++ clean (psComm p))
                         [psState p] (pct1 (lpCpuPct lp)) (bytes (psRss p))
                         (if psHwm p > 0 then bytes (psHwm p) else dash) (dur (lpAge lp))
                         (show (psThreads p)) (io (psReadBytes p)) (io (psWriteBytes p))
             | lp <- take maxProcRows live, let p = lpSample lp ]
          ++ [ "  " ++ colR 7 "\x2026" ++ "  and " ++ show more
                 ++ (if more == 1 then " more process" else " more processes") | more > 0 ]
    more = length live - maxProcRows
    io n = if n < 0 then dash else bytes n
    procRow pid prog s cpu rss pk age thr rd wr =
      colR 7 pid ++ "  " ++ col 22 prog ++ "  " ++ col 1 s ++ "  " ++ colR 6 cpu ++ "  " ++ colR 7 rss
        ++ "  " ++ colR 7 pk ++ "  " ++ colR 7 age ++ "  " ++ colR 4 thr ++ "  " ++ colR 7 rd ++ "  " ++ colR 7 wr

recentSection :: Maybe Int -> Double -> [CmdRun] -> Int -> [String]
recentSection _ _ [] _ = []
recentSection tz mono runs idW =
  [ "### Recent commands", ""
  , "> " ++ " " ++ row (col idW "#") "started" "time" "exit" "peak" "average" "cpu" "eff" "memory" "command" ]
  ++ [ lead idW glyph r ++ drop idW (row (idCell idW r) (clock tz (crStartWall r)) (dur wall) ex
                             (num (bytes (crPeakRss r))) (num (bytes (crAvgRss r)))
                             (num (dur (crCpuSecs r)))
                             (if has && wall >= 0.05 then pct (crCpuSecs r / wall * 100) else dash)
                             (spark 6 (toList (crRssSpark r)))
                             (code cmdW (crCmd r)))
     | r <- take reportMaxRecent runs
     , let (glyph, ex) = exitCells (crExit r)
           wall = wallOf mono r
           has  = not (null (crProcs r))
           num s = if has then s else dash ]
  ++ concat [ [ "", plural older "older command" ++ (if older == 1 then " is" else " are")
                      ++ " in the CSV export (`e`)." ] | older > 0 ]
  ++ concat [ [ "", "*No shell integration for some commands: their command lines and times are estimates,"
                      ++ " exit status unknown.*" ] | any (not . crExact) (take reportMaxRecent runs) ]
  ++ [ "" ]
  where
    older = length runs - reportMaxRecent
    cmdW  = reportWidth - (3 + strCells (row (col idW "#") "" "" "" "" "" "" "" "" ""))
    row i started time ex pk avg cpu eff mem cmd =
      i ++ "  " ++ col 8 started ++ "  " ++ colR 7 time ++ "  " ++ col 4 ex ++ "  " ++ colR 7 pk ++ "  "
        ++ colR 7 avg ++ "  " ++ colR 7 cpu ++ "  " ++ colR 5 eff ++ "  " ++ col 6 mem ++ "  " ++ cmd

heaviestSection :: Double -> [CmdRun] -> Int -> [String]
heaviestSection mono runs idW
  | length runs < 2 = []
  | otherwise =
      [ "### Heaviest", "" ]
      ++ [ line "most memory" (bytes (crPeakRss r)) r | r <- top crPeakRss, crPeakRss r > 0 ]
      ++ [ line "longest" (dur (wallOf mono r)) r | r <- top (wallOf mono) ]
      ++ [ line "most CPU" (dur (crCpuSecs r)) r | r <- top crCpuSecs, crCpuSecs r > 0 ]
      ++ [ "" ]
  where
    -- the newest of equals
    top :: Ord a => (CmdRun -> a) -> [CmdRun]
    top f = [ maximumBy (comparing (\r -> (f r, crId r))) runs ]
    line label value r =
      let pre = lead idW (fst (exitCells (crExit r))) r ++ "  " ++ col 12 label ++ "  " ++ col 13 (bold value) ++ "  "
      in pre ++ code (reportWidth - strCells pre) (crCmd r)

programsSection :: TermStats -> [String]
programsSection st
  | null progs = []
  | otherwise =
      [ "### Programs", ""
      , "> " ++ " " ++ row "program" "runs" "failed" "total time" "avg time" "max peak" "avg peak" "cpu time" ]
      ++ [ "   " ++ row (clean (paName a)) (show (paRuns a)) (show (paFailed a)) (dur (paWall a))
                        (dur (paAvgWall a)) (mem (paMaxPeak a)) (mem (paAvgPeak a))
                        (if paMemRuns a > 0 then dur (paCpuSecs a) else dash)
         | a <- take maxProgRows progs, let mem n = if paMemRuns a > 0 then bytes n else dash ]
      ++ [ "   \x2026 and " ++ plural (length progs - maxProgRows) "more program" | length progs > maxProgRows ]
      ++ [ "" ]
  where
    progs = statsPrograms st
    row name runs failed total avg mx av cpu =
      col 18 name ++ "  " ++ colR 5 runs ++ "  " ++ colR 6 failed ++ "  " ++ colR 10 total ++ "  "
        ++ colR 8 avg ++ "  " ++ colR 8 mx ++ "  " ++ colR 8 av ++ "  " ++ colR 8 cpu

------------------------------------------------------------------------------
-- Lines back to commands

-- | The command a report line belongs to: the id after the status glyph at
-- the start of the line (a bare @#id@ or a @| #id |@ table cell is read
-- too). Lines of a running command's figures and process table carry no id;
-- 'reportLocate' resolves those.
reportRunAt :: Text -> Maybe Int
reportRunAt line = case T.unpack (T.take 24 line) of
  (g : rest) | g `elem` ("\x2713\x2717\x26a1\x25cf\x00b7|" :: String) -> hashId (dropWhile (== ' ') rest)
  s -> hashId s
  where
    hashId ('#' : rest)
      | (ds@(_ : _), after) <- span isDigit rest
      , length ds <= 9
      , case after of { [] -> True; (c : _) -> c == ' ' || c == '|' } = Just (read ds)
    hashId _ = Nothing

-- | For line @n@ (from 0) of the report's lines: the terminal the line is
-- about (its index in the list given to 'renderReport') and the command, if
-- the line is a command's or lies in the running command's block. 'Nothing'
-- above the first terminal.
reportLocate :: [Text] -> Int -> Maybe (Int, Maybe Int)
reportLocate ls n
  | n < 0 = Nothing
  | otherwise = case splitAt n ls of
      (before, line : _) ->
        let (term, inRun, runId) = foldl' step (-1 :: Int, False, Nothing) (before ++ [line])
            own = reportRunAt line
        in if term < 0 then Nothing
           else Just (term, case own of
                              Just i  -> Just i
                              Nothing -> if inRun then runId else Nothing)
      _ -> Nothing
  where
    step (term, inRun, runId) l
      | "## " `T.isPrefixOf` l             = (term + 1, False, Nothing)
      | "### Running now" `T.isPrefixOf` l = (term, True, Nothing)
      | "### " `T.isPrefixOf` l            = (term, False, Nothing)
      | "---" `T.isPrefixOf` l             = (-1, False, Nothing)
      | inRun, Just i <- reportRunAt l     = (term, True, Just i)
      | otherwise                          = (term, inRun, runId)

------------------------------------------------------------------------------
-- CSV

-- | Every finished command of every terminal, oldest first within a
-- terminal: a header and one row each, quoted as RFC 4180 asks (lines end
-- in LF, as the rest of the editor's own documents do).
reportCsv :: [ReportTerm] -> Text
reportCsv terms = T.unlines (header : concatMap rows terms)
  where
    header = "terminal,id,start,command,cwd,duration_s,exit,peak_rss_bytes,avg_rss_bytes,cpu_s,samples"
    rows rt = [ T.intercalate "," (map field (cells (rtName rt) r)) | r <- reverse (statsRuns (rtStats rt)) ]
    cells name r =
      [ name, num (crId r), T.pack (iso (crStartWall r)), crCmd r, crCwd r
      , T.pack (showFFloat (Just 3) (wallOf (crStart r) r) "")
      , maybe T.empty num (crExit r)
      , num (crPeakRss r), num (crAvgRss r)
      , T.pack (showFFloat (Just 2) (crCpuSecs r) ""), num (crSamples r) ]
    num = T.pack . show
    field t
      | T.any (\c -> c == ',' || c == '"' || c == '\n' || c == '\r') t
          || " " `T.isPrefixOf` t || " " `T.isSuffixOf` t = "\"" <> T.replace "\"" "\"\"" t <> "\""
      | otherwise = t
