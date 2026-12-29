-- Compile only for differential testing. Each line is one physical key as
-- space-separated bytes. Blank lines begin an independent editing session.
module Main where
import Cmedit.Editor
import Cmedit.Input
import Cmedit.TextBuffer
import Cmedit.Types
import Control.Monad (foldM, void)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Lazy as BL
import qualified Data.ByteString.Builder as BB
import qualified Cmedit.Gfx as Gfx
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import Data.IORef
import Data.Char (ord, chr)
import qualified Cmedit.Csv as C
import qualified Cmedit.Definition as D
import qualified Cmedit.Xlsx as X
import qualified Cmedit.QuickOpen as Q
import qualified Cmedit.Search as Search
import qualified Cmedit.Syntax as S
import qualified Cmedit.Render as Render
import qualified Cmedit.Formula as F
import qualified Data.Sequence as Seq
import qualified Cmedit.About as A
import qualified Cmedit.Image as I
import qualified Cmedit.ImageRetouch as R
import qualified Cmedit.Rtf as Rtf
import qualified Cmedit.Docx as Docx
import qualified Cmedit.Inflate as Inflate
import qualified Cmedit.Epub as Epub
import qualified Cmedit.Odf as Odf
import qualified Cmedit.Geom as Geo
import qualified Cmedit.PageGlyph as PG
import qualified Cmedit.Pdf as PDF
import qualified Cmedit.PdfObj as PO
import qualified Data.Array.Unboxed as UA
import qualified Data.Map.Strict as Map
import qualified Cmedit.Lint as L
import qualified Cmedit.Regex as Rx
import qualified Cmedit.Link as Link
import qualified Cmedit.Menu as Menu
import qualified Cmedit.TermCouple as K
import qualified Cmedit.VtScreen as V
import qualified Cmedit.VtImage as G
import qualified Data.IntSet as IS
import Data.Bits (xor)
import qualified Cmedit.TermTypes as M
import qualified Cmedit.TermStats as TS
import qualified Cmedit.TermReport as TR
import Data.Foldable (toList)
import System.Environment (getArgs)
import Data.List (intercalate)
import Data.Word (Word8, Word64)

parse :: [Word8] -> IO Key
parse bytes = do
  ref <- newIORef (BS.pack bytes)
  let pop = atomicModifyIORef' ref $ \s -> case BS.uncons s of
        Just (c,r) -> (r,Just c)
        Nothing -> (s,Nothing)
      chunk = atomicModifyIORef' ref (\b -> (BS.empty,b))
  nextKey (ByteSource pop (const pop) chunk (\s -> modifyIORef' ref (s <>)))

-- Expose the parsed event before focus, menu or editor guards see it.
-- Keep a shared wire representation for the two implementations.
inputEvent :: Key -> String
inputEvent k = case k of
  KChar c -> ch "Char" c
  KCtrlChar c -> ch "Ctrl" c
  KCtrlShiftChar c -> ch "CtrlShift" c
  KAltChar c -> ch "Alt" c
  KFn n m -> nav ("F" ++ show n) m
  KArrow d m -> nav (drop 1 (show d)) m
  KHome m -> nav "Home" m
  KEnd m -> nav "End" m
  KPageUp m -> nav "PageUp" m
  KPageDown m -> nav "PageDown" m
  KInsert m -> nav "Insert" m
  KDelete m -> nav "Delete" m
  KFocus b -> "Focus " ++ flag b
  KMouse e -> unwords ["Mouse", drop 2 (show (meButton e)), show (meCol e), show (meRow e),
                       flag (mePressed e), flag (meDrag e), flags (meMods e)]
  KPaste t -> unwords ("Paste" : map (show . ord) (T.unpack t))
  KReply _ -> "Reply"
  KUnknown [] -> error "unexpected EOF"
  KUnknown _ -> "Unknown"
  _ -> drop 1 (show k)
  where
    ch kind c = kind ++ " " ++ show (ord c)
    nav kind m = kind ++ " " ++ flags m
    flag = show . fromEnum
    flags m = concatMap flag [modShift m, modAlt m, modCtrl m]

initial :: Editor
initial = newEditor (40,120) defaultConfig

-- The optional session header gives both cores the same viewport, editing
-- preferences and syntax path. A clipboard request is answered from the
-- editor itself. No desktop clipboard or user configuration is involved.
step :: Bool -> Editor -> String -> IO Editor
step _ _ "" = pure initial
step _ _ ('@':args) = case words args of
  [rows,cols,tab,spaces,auto,wrap,nums,vbar,hbar,path] ->
    let cfg = defaultConfig { cfgTabWidth = read tab, cfgTabsToSpaces = spaces == "1"
                            , cfgAutoIndent = auto == "1", cfgWordWrap = wrap == "1"
                            , cfgLineNumbers = nums == "1", cfgScrollBarV = vbar == "1"
                            , cfgScrollBarH = hbar == "1" }
    in pure (newEditor (read rows, read cols) cfg) { edPath = if path == "-" then Nothing else Just path }
  _ -> error "bad edit trace header"
step viewport ed line = do
  key <- parse (map read (words line))
  let (updated, effects) = update key ed
      e = case effects of
        [EffPaste] -> applyPaste (edClipboard updated) updated
        _ -> updated
      Pos l c = edCursor e
      anchor = case edSelAnchor e of
          Just (Pos y x) | (y,x) /= (l,c) -> [y,x]
          _ -> [-1,-1]
      nums = [l,c] ++ anchor ++ [fromEnum (edModified e), fromEnum (edOverwrite e),
             length (edUndo e),length (edRedo e),edDesiredCol e] ++
             (if viewport then [edTop e, edLeft e, fromEnum (edWordWrap e), fromEnum (edShowLineNumbers e),
                                loTextWidth (computeLayout e), loTextHeight (computeLayout e)] else [])
      encode = intercalate "," . map (show . ord) . T.unpack
  putStrLn $ unwords (map show nums) ++ "|" ++ encode (bufferToText LF False (edBuffer e)) ++ "|" ++ encode (edClipboard e)
  pure e

main :: IO ()
main = do
  args <- getArgs
  input <- getContents
  case args of
    ["pdf-select"] -> mapM_ pdfSelection (lines input)
    ["activity",count] -> putStr (activity (read count))
    ["rich",kind] -> mapM_ (putStrLn . rtfLayout kind) (lines input)
    ["sixel",path,w,h] -> do
      bytes <- BS.readFile path
      BL.putStr (BB.toLazyByteString (Gfx.sixelEncode (read w) (read h) bytes))
    ["inflate",path] -> do
      bytes <- BS.readFile path
      either fail BS.putStr (Inflate.inflateDyn bytes 0 (8*1024*1024))
    ["input"] -> mapM_ (\line -> parse (map read (words line)) >>= putStrLn . inputEvent) (lines input)
    ["scope"] -> mapM_ (putStrLn . searchScope) (lines input)
    ["definition"] -> mapM_ (putStrLn . declaration) (lines input)
    ["quick"] -> void (foldM quickStep blankPicker (lines input))
    ["syntax-styles"] -> mapM_ putStrLn tokenStyles
    ["ui-styles"] -> mapM_ putStrLn uiStyles
    ["menus"] -> mapM_ putStrLn menus
    ["settings"] -> mapM_ putStrLn
      [ intercalate "\t" ([maybe "" T.unpack section, T.unpack label,
                          show (current defaultConfig)] ++ map T.unpack choices)
      | (section, label, choices, current, _) <- settingsSpec ]
    ["syntax"] -> void (foldM syntaxStep S.initialState (lines input))
    ["formula",sheet,lookupSheet] -> formula sheet lookupSheet
    ["retouch"] -> mapM_ (putStrLn . retouch) (lines input)
    ["about"] -> mapM_ (putStrLn . wordmark) [(w,f) | w <- [4,20,35,40,44,48,51],
                                                f <- [0..A.aboutTotalFrames] ++ [200]]
    ["table"] -> void (foldM tableStep initial (lines input))
    ["csv"] -> mapM_ (putStrLn . csv) (lines input)
    ["links"] -> mapM_ (putStrLn . linkRecords) (lines input)
    ["regex"] -> mapM_ (putStrLn . regexTrace) (lines input)
    ["lint"] -> mapM_ (putStrLn . lint) (lines input)
    ["vt"] -> mapM_ (putStrLn . terminal False) (lines input)
    ["vtgfx"] -> mapM_ (putStrLn . terminal True) (lines input)
    ["viewport"] -> void (foldM (step True) initial (lines input))
    _ -> void (foldM (step False) initial (lines input))

-- Compare the visible attributes, independent of how either parser
-- coalesces adjacent runs. Input contains character values, including
-- literals that would otherwise break this line-oriented protocol.
rtfLayout :: String -> String -> String
rtfLayout kind s = case map read (words s) of
  w:t:cs -> let input = T.pack $ map chr cs
                bs = TE.encodeUtf8 input
                pars = case kind of
                  "docx" -> fst (Docx.docxPars bs)
                  "epub" -> Epub.htmlPars bs
                  "odt" -> fst (Odf.odfPars bs)
                  "rtf" -> Rtf.parseRtf input
                  _ -> error "unknown rich text source"
                doc = Rtf.mkRtfDocFrom Rtf.RtfFromBuffer Seq.empty T.empty pars
            in if w == 0 then unwords $ map (show . ord) $ T.unpack $ Rtf.rtfPlainText doc
               else intercalate "|" $ map row $ toList $ Rtf.layoutRtf t w pars
  _ -> error "bad RTF sample"
  where
    row l = unwords (show (Rtf.rlPad l) : flag (Rtf.rlRule l) :
                      zipWith (cell l) [0..] (T.unpack $ Rtf.rlText l))
    flag b = if b then "1" else "0"
    cell l i c = show (ord c) ++ "/" ++ concatMap flag
                     [Rtf.rfBold f || Rtf.rfSize f >= 28, Rtf.rfItalic f,
                      Rtf.rfUnder f, Rtf.rfStrike f] ++ color
      where
        f = case [fmt | (a,b,fmt) <- Rtf.rlSpans l, a <= i && i < b] of
          z:_ -> z
          [] -> Rtf.defaultFmt
        color = case Rtf.rfColor f of
          Just (ColorRGB r g b) -> "/" ++ intercalate "," (map show [r,g,b])
          _ -> ""

-- Fresh documents keep every path and label deterministic. Include
-- menu geometry, visible accelerator text and the actual mnemonic.
menus :: [String]
menus =
    [ intercalate "\t" ([scenario, T.unpack (Menu.menuTitleDisp menu),
                          show col, show x, show y, show (inner + 2), show h]
                         ++ map entry (entriesFor e i))
    | (scenario, e) <- states
    , (i, col, menu) <- menuBarSlots e
    , let (y, x, h, inner) = dropdownGeom e { edMenu = Menu.MenuState i True 0 } ]
  where
    entry Menu.MESep = "-"
    entry (Menu.MEItem label shortcut _) =
        let (plain,_) = Menu.parseMnemonic label
        in T.unpack plain ++ "|" ++ T.unpack shortcut ++ "|" ++ maybe "" pure (Menu.mnemonicChar label)
    load name text = setLoaded name (LoadResult (fromText text) LF Utf8 True False Nothing) initial
    txt = load "/work/sample.txt" "alpha\nbeta"
    csv = load "/work/sample.csv" "a,b\n1,2"
    edit = fst (update (KChar 'q') txt)
    gfx = setCellPx (10,20) (setGfxCaps True True False txt)
    folder = dirViewLoaded "/work" [("/work/alpha",False,Just 1)]
             (fst (openFolderView "/work" (setCellPx (10,20) (setGfxCaps True True False initial))))
    states = [("initial",initial),("text",txt),("edited",edit),
              ("selected",fst (update (KCtrlChar 'a') txt)),
              ("second",fst (update (KCtrlChar 'n') edit)),
              ("csv",csv),("csv-ro",csv{edReadOnly=True}),
              ("graphics",gfx),("folder",folder),
              ("details",fst (update (KCtrlChar '2') folder{edKittyKeys=True}))]

searchScope :: String -> String
searchScope row = case T.splitOn "\t" (T.pack row) of
  [pat, incl, excl, file] ->
    let parse = Search.parseGlobs . T.replace "\x1e" "\n"
        path = T.unpack file
        base = reverse (takeWhile (/= '/') (reverse path))
    in map (\b -> if b then '1' else '0')
       [ Search.globMatch (T.unpack pat) path
       , Search.pathIncluded (parse incl) (parse excl) path
       , Search.dirPruned (parse excl) base
       , Search.binaryExtension base ]
  _ -> error "unknown scope record"

-- As in defSeedItems and defFound, keep the first declaration on a line.
declaration :: String -> String
declaration row =
  let (path, rest) = break (== '\t') row
      (name, line) = break (== '\t') (drop 1 rest)
  in case D.langOf path of
       Nothing -> "?"
       Just lang -> case D.defLineCols lang (T.pack name) (T.pack (drop 1 line)) of
         [] -> "-"
         ((col,_):_) -> show col

blankPicker :: Q.QuickOpen
blankPicker = Q.newQuickOpen 1 "/w" [] []

quickStep :: Q.QuickOpen -> String -> IO Q.QuickOpen
quickStep _ "" = pure blankPicker
quickStep picker (op:body) = do
  let p = case op of
        '+' -> Q.qoAddFiles (T.splitOn "|" (T.pack body)) picker
        '?' -> Q.qoEditField (const (Search.mkField (T.pack body))) picker
        '>' -> Q.qoSelTo (read body) 10 picker
        _ -> error "unknown picker command"
      one (s,name,marks) = show s ++ ":" ++ T.unpack name ++ ":" ++ intercalate "," (map show marks)
  putStrLn (unwords (map show [Q.qoTotal p,Q.qoSel p]) ++ "|" ++ intercalate "|" (map one (Q.qoMatches p)))
  pure p

-- Each row contains the logical foreground and flags, before remapping
-- default colours onto a theme's page.
themeList :: [Render.Theme]
themeList = [Render.defaultTheme,Render.lightTheme,Render.cherryBlossomTheme,
             Render.flashbangTheme,Render.midnightTheme,Render.graphiteTheme]

color :: Color -> Int
color (ColorRGB r g b) = 16777216 + fromIntegral r * 65536 + fromIntegral g * 256 + fromIntegral b
color (Color256 n) = fromIntegral n + 1
color c = length (takeWhile (/=c) [Default,Black,Red,Green,Yellow,Blue,Magenta,Cyan,White,
          BrightBlack,BrightRed,BrightGreen,BrightYellow,BrightBlue,BrightMagenta,BrightCyan,BrightWhite])

uiStyles :: [String]
uiStyles =
  [ unwords (map show (color fg : color bg : map (fromEnum . (`hasAttr` flags)) attrs))
  | th <- themeList
  , get <- [Render.thText,Render.thGutter,Render.thGutterCur,Render.thMenuBar,
            Render.thMenuActive,Render.thMenuItem,Render.thMenuSel,Render.thMenuAccel,
            Render.thStatus,Render.thStatusKey,Render.thHint,Render.thHintKey,
            Render.thSelection,Render.thDialog,Render.thDialogTitle,Render.thField,
            Render.thFieldFocus,Render.thButton,Render.thButtonFocus,Render.thWhitespace,
            Render.thFindMatch,Render.thBracket,Render.thScrollbar,
            diagnostic Render.thDiagErr,diagnostic Render.thDiagWarn,diagnostic Render.thDiagInfo,
            Render.thGutterDiag,Render.thDialogDim]
  , let Style fg bg flags = get th ]
  where
    diagnostic get th = Style (get th) Default attrNone
    attrs = [attrBold,attrDim,attrItalic,attrUnderline,attrReverse,attrStrike,attrUndercurl]

tokenStyles :: [String]
tokenStyles =
    [ unwords (map show [color fg,bold,italic,underline])
    | theme <- themeList
    , tok <- [S.TkText,S.TkKeyword,S.TkType,S.TkString,S.TkComment,S.TkNumber,S.TkFunction,
              S.TkBuiltin,S.TkDecorator,S.TkTag,S.TkAttr,S.TkHeading,S.TkEmph,S.TkStrong,
              S.TkCode,S.TkLink,S.TkPunct,S.TkProperty]
    , let Style fg _ flags = Render.thTokens theme tok
          [bold,italic,underline] = map (fromEnum . (`hasAttr` flags)) [attrBold,attrItalic,attrUnderline] ]

-- Compare the end of each token run in character coordinates as well as
-- the complete carry state, including the depth of a nested comment.
syntaxStep :: S.HlState -> String -> IO S.HlState
syntaxStep _ "" = pure S.initialState
syntaxStep st wire = case words wire of
  ext:body | Just lang <- S.langForPath (Just ("x." ++ ext)) -> do
    let (runs, st') = S.lexLineRuns lang st (T.pack (map (chr . read) body))
        out n (S.TokRun k tok : more) =
          let name = if tok == S.TkString then "Str" else drop 2 (show tok)
          in (show (n+k) ++ name) : out (n+k) more
        out _ [] = []
        state = case st' of
          S.StBlock -> "Block(1)"
          S.StNestComment d -> "Block(" ++ show d ++ ")"
          S.StString c -> "Quoted(" ++ show c ++ ")"
          S.StTriple c -> "Triple(" ++ show c ++ ")"
          _ -> drop 2 (show st')
    putStrLn (unwords (state : out 0 runs))
    pure st'
  _ -> error "unknown syntax"

-- Drive the original XML parser and whole-book evaluation together.
formula :: FilePath -> FilePath -> IO ()
formula sheet lookupSheet = do
  let parseSheet name bytes = let (g,fs,_) = X.sheetGrid Seq.empty bytes in (name,g,fs)
      cell = intercalate "," . map (show . ord) . T.unpack
  a <- parseSheet "Calc" <$> BS.readFile sheet
  b <- parseSheet "Other Sheet" <$> BS.readFile lookupSheet
  let (sheets,yes,no) = X.resolveFormulas [a,b]
  putStrLn (unwords (map T.unpack F.supportedFunctions))
  putStrLn (show yes ++ " " ++ show no)
  mapM_ (putStrLn . intercalate ";" . map cell . toList) (snd (head sheets))

-- Last writer wins, including the blanks on the flying D.
wordmark :: (Int, Int) -> String
wordmark (w,f) = unwords (map show [w,f] ++
    [intercalate "," (map show [y,x,ord ch,fromIntegral r,fromIntegral g,fromIntegral b])
    | ((y,x), Cell ch (Style (ColorRGB r g b) _ _)) <-
        Map.toAscList (Map.fromList (A.aboutFrameCells w f))])

-- All fields and dimensions, including ragged records. LF, CR and CRLF are
-- normalized just as they are for the text buffer on file load.
csv :: String -> String
csv wire = case map (chr . read) (words wire) of
  [] -> ""
  delim:source ->
    let body = T.replace "\r" "\n" (T.replace "\r\n" "\n" (T.pack source))
        view = C.mkCsvView delim body
    in csvGrid view

csvGrid :: C.CsvView -> String
csvGrid view =
  let field = intercalate "," . map (show . ord) . T.unpack
      row r v = show (C.rowLineCount view r) ++ ":" ++ intercalate ";" (map field (C.rowToList v))
  in intercalate "," (map show (C.columnWidths view)) ++ "|" ++
     intercalate "|" (zipWith row [0..] (toList (C.csvRows view)))

-- Exercise the real editor dispatch and the system clipboard callback.
-- Compare the live grid rather than edBuffer, which is stale in this view.
tableStep :: Editor -> String -> IO Editor
tableStep ed line = do
  let text = T.pack . map (chr . read) . words
  (e, effects) <- case line of
      '@':delim:body -> do
        let path = if delim == 't' then "trace.tsv" else "trace.csv"
            lr = LoadResult (fromText (text body)) LF Utf8 True False Nothing
        pure (setLoaded path lr initial, [])
      'p':body -> pure (applyPaste (text body) ed, [])
      _ -> do
        key <- parse (map read (words line))
        pure (update key ed)
  case edCsv e of
    Nothing -> putStrLn "text"
    Just v -> do
      let (ay, ax) = maybe (-1,-1) id (C.csvSelAnchor v)
          edit = maybe (-1) fst (C.csvEdit v)
          state = [C.csvCurRow v, C.csvCurCol v, ay, ax, edit, fromEnum (C.isModified v),
                   length (C.csvUndo v), length (C.csvRedo v)]
          copied = case [s | EffCopy s <- effects] of
            [] -> "-"
            x:_ -> intercalate "," (map (show . ord) (T.unpack x))
      putStrLn $ unwords (map show state) ++ "|" ++ copied ++ "|" ++ csvGrid v
  pure e

terminal :: Bool -> String -> String
terminal pictures wire = case map read (words wire) of
  r:c:bytes ->
    let base = V.newVtScreen 100 r c
        start = if pictures then V.vtSetHost (M.VtHost (Just (8,16)) True) base else base
        (v,events)=V.feed (BS.pack (map fromIntegral bytes)) start
        (y,x) = maybe (-1,-1) id (V.vtCursor v)
        m=V.vtModes v
        state=[y,x,V.vtScrollbackLen v,V.vtFirstAbs v,fromEnum (V.vtAltActive v),
               fromEnum (M.vmBracketedPaste m),fromEnum (M.vmAppCursor m),fromEnum (M.vmFocusEvents m),
               M.vmKittyFlags m]
        output = T.intercalate "\n" (V.vtScreenText v)
        replies = BS.unpack (BS.concat [ b | M.VtReply b <- events ])
    in unwords (map show state) ++ "|" ++ intercalate "," (map (show . ord) (T.unpack output)) ++ "|" ++ intercalate "," (map show replies)
       ++ if pictures then concatMap (visible v (r,c)) [0,5,100] else ""
  _ -> ""
  where
    visible v grid back = "|" ++ intercalate ";" [ describe row p im
        | (row,p) <- G.drawnPlaces grid (V.vtViewPlaces v back), Just im <- [V.vtImage v (G.vpImg p)] ]
    describe row p im =
      let (sx,sy,w,h) = G.vpSrc p
          (ox,oy) = G.vpOff p
          (t,b) = G.halfBlockAt im p 0 0
          fields = [row,G.vpCol p,G.vpCols p,G.vpRows p,G.vpPid p,G.vpZ p,fromEnum (G.vpSixel p),
                    IS.size (G.vpErased p),sx,sy,w,h,ox,oy,G.viKid im,G.viNum im,G.viW im,G.viH im,t,b]
          hash = BS.foldl' (\a n -> (a `xor` fromIntegral n) * 1099511628211) (14695981039346656037 :: Word64) (G.viRGBA im)
      in intercalate "," (map show fields ++ [show hash])

lint :: String -> String
lint wire = case map read (words wire) of
  tool:source ->
    let msg = T.pack (map chr source)
        levels L.SevError = "0"
        levels L.SevWarning = "1"
        levels L.SevInfo = "2"
        enc = intercalate "," . map (show . ord)
        entry path l c level code s = intercalate ":" [enc path,show l,show c,levels level,enc (T.unpack code),enc (T.unpack s)]
        lints = [L.LRuff, L.LFlake8, L.LEslint, L.LStylelint, L.LPyright, L.LShellcheck]
    in intercalate "|" $ if tool == 6
       then [entry (K.tePath d) (K.teLine d) (K.teCol d) (K.teSev d) "" (K.teMsg d) | d <- K.parseErrors msg]
       else [entry "" (L.dgLine d) (L.dgCol d) (L.dgSev d) (L.dgCode d) (L.dgMsg d) | d <- L.parseLintOutput (lints !! tool) "" msg]
  _ -> ""


-- Check both paths and URLs, including Unicode scalar offsets, percent
-- encoding and the ID used to group links in separate OSC 8 spans.
linkRecords :: String -> String
linkRecords line =
  let raw = map (chr . read) (words line)
      target uri = Link.linkIdOf uri ++ ":" ++ T.unpack uri
      path = maybe "" target (Link.filePathUri raw)
      spanText (a,b,u) = show a ++ ":" ++ show b ++ ":" ++ target u
  in intercalate "|" (path : map spanText (Link.urlSpans (T.pack raw)))

-- Eighth-pixel coordinates keep the traces exact under either floating
-- point representation. Hash every RGBA channel, including untouched bytes.
retouch :: String -> String
retouch wire = case map read (words wire) of
  mode:w:h:patternId:size:dx:dy:coords ->
    let eighth n = fromIntegral (n :: Int) / 8
        points (x:y:rest) = Geo.Pt (eighth x) (eighth y) : points rest
        points _ = []
        px x y = map fromIntegral $ case patternId of
          1 -> [x*19+y*3,x+y*71,x*y*7,if (x+y) `mod` 4 == 0 then 0 else x*17+y*43]
          2 | blemish -> [8,14,9,255]
            | otherwise -> [97+x,130+y,112+x+y,255]
          3 | blemish -> [249,19,190,255]
            | otherwise -> [128+checker,92-checker,187+checker,255]
          4 -> [120,139,218,255]
          5 -> [x*137+y*211,x*y*73+x*53,x*97+y*73,255]
          _ -> [x*3+y,x+y*3,x+y*2,255]
          where blemish = (x-w `div` 2)^2+(y-h `div` 2)^2 < 9
                checker = if (x `div` 3+y `div` 3) `mod` 2 == 0 then 48 else -48
        img = I.Image w h "RGBA" $ UA.listArray (0,w*h*4-1)
                [v | y <- [0..h-1], x <- [0..w-1], v <- px x y]
        brush = R.Brush (max 1 (fromIntegral size/2)) 0.55
        off = (eighth dx,eighth dy)
        op = case mode of
          0 -> R.OpClone off
          1 -> R.OpHeal off
          2 -> R.OpSpot
          3 -> R.OpFilter R.BoxBlur size
          _ -> R.OpFilter R.Pixelate size
        run = do
          p <- R.applyRetouchAfter img brush (points coords) op
          if R.patchEmpty p then Right img else R.applyPatch p img
    in case run of
      Left msg -> "error " ++ msg
      Right out -> show $ BS.foldl' (\a n -> (a `xor` fromIntegral n) * 1099511628211)
          (14695981039346656037 :: Word64) (BS.pack (UA.elems (I.imgPix out)))
  _ -> error "bad retouch trace"

-- Compare leftmost priority, capture substitution, empty matches and
-- offsets in Unicode scalar values. A negative number separates fields.
regexTrace :: String -> String
regexTrace wire = case map read (words wire) of
  flag:payload ->
    let (pattern0,rest) = break (<0) payload
        (template,rest') = break (<0) (drop 1 rest)
        value = T.pack . map chr
        source = value (drop 1 rest')
    in case Rx.compile (flag == 0) (value pattern0) of
      Left _ -> "invalid"
      Right re ->
        let matches = intercalate ";" [ show a ++ "," ++ show b | (a,b) <- Rx.lineMatches re source ]
            (n,result) = Rx.replaceLine re (value template) source
        in matches ++ "|" ++ show n ++ "|" ++ intercalate "," (map (show . ord) (T.unpack result))
  _ -> error "missing regex flags"

-- Compare the actual page selection path in both readers. One page per
-- fixture, followed by the rectangle queries in scene coordinates.
pdfSelection :: String -> IO ()
pdfSelection job = do
  let path : coords = words job
      codes = intercalate "," . map (show . ord) . T.unpack
      numbers = unwords . map show
      rect (Geo.Rect x0 y0 x1 y1) = [x0,y0,x1,y1]
      queries (x:y:u:v:rest) = Geo.Rect x y u v : queries rest
      queries [] = []
      queries _ = error "incomplete PDF rectangle"
  bytes <- BS.readFile path
  case PO.parsePdfFile bytes of
    Right f | p:_ <- PO.pdfPages f -> do
      let gs = PDF.pdfPageGlyphs f p
      putStrLn ("P\t" ++ path)
      mapM_ (\g -> putStrLn (intercalate "\t"
        ["G", show (PG.pgDir g), codes (PG.pgText g),
          numbers [PG.pgX0 g,PG.pgTop g,PG.pgX1 g,PG.pgBot g,PG.pgBase g,PG.pgSize g]])) gs
      mapM_ (\q -> let selected = PDF.pdfGlyphsIn q gs
                   in putStrLn (intercalate "\t" ["S",codes (PDF.pdfGlyphsText selected),
                        numbers (concatMap rect (PDF.pdfGlyphRects selected))]))
            (queries (map read coords))
    _ -> error ("failed to read " ++ path)

-- Synthetic OSC 133 boundaries and a known clock, without executing any
-- programs. Exercise the same report and CSV builders used by F9 and e.
activity :: Int -> String
activity count = T.unpack $ TR.renderReportTz 3600 now (epoch + now) 0 terms
                      <> "\n---CSV---\n" <> TR.reportCsv terms
  where
    epoch = 1700000000
    now = fromIntegral count * 10 + 3
    cwd = "/work/試験"
    run i command trusted st = TS.statsMark t (epoch + t) i (M.MarkExec (Just command) trusted) cwd st
      where t = fromIntegral i * 10
    -- Quarter seconds are exact in both clocks so ties exercise the
    -- newest-id rule rather than floating-point subtraction noise.
    ended st i =
      let t = fromIntegral i * 10 + 1 + fromIntegral (i `mod` 4) / 4
          cmd = ["echo hello","printf \"a,b\"","A=b /bin/make -j4","echo 界"] !! (i `mod` 4)
          exit = [0,1,130,143] !! (i `mod` 4)
      in TS.statsMark t (epoch + t) i (M.MarkDone (Just exit)) cwd (run i cmd True st)
    prior = foldl ended (TS.emptyStats 200) [0 .. count - 1]
    busy = count == 3 || count == 41
    stats = if busy then run count "make all" False prior else prior
    terms = [ TR.ReportTerm "Terminal 1" cwd "bash" True stats | count >= 0 ]
