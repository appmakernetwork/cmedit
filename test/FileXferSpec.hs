{-# LANGUAGE LambdaCase, OverloadedStrings #-}
-- | Tests for file transfer over the tty (kitty's OSC 5113, plan 0051): the
-- codec ("Cmedit.FileXfer"), the reply parser's bulk path ("Cmedit.Input"),
-- the gating decision ("Cmedit.Caps"), the paste of dropped files, the
-- streamed zlib body, the hub's menus, dialogs and Esc, and the sessions
-- themselves ("Cmedit.XferEngine") against a terminal played here, on
-- scratch folders under @~/.cache/cmedit-work@.
--
-- Spec.hs calls 'fileXferSpec' with its own @check@.
module FileXferSpec (fileXferSpec) where

import Control.Concurrent (forkIO, killThread, threadDelay)
import Control.Concurrent.STM
import Control.Exception (SomeException, evaluate, finally, try)
import Control.Monad (forM_, unless, when)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Char8 as BC
import Data.Bits (xor)
import Data.Char (ord)
import Data.IORef
import Data.List (isInfixOf, isPrefixOf, sort)
import qualified Data.Map.Strict as M
import Data.Maybe (isJust, isNothing)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import Data.Word (Word8)
import System.Directory
import System.FilePath ((</>), takeFileName, takeDirectory)
import System.Posix.Process (getProcessID)

import Cmedit.Caps (supportsFileTransfer)
import Cmedit.ConfigFile (defaultConfig)
import Cmedit.Deflate (adler32)
import qualified Cmedit.DirView as DV
import Cmedit.Dialog (Dialog(..), DialogKind(..), fieldValue)
import Cmedit.Editor
import Cmedit.EditorState (CtxMenu(..), CtxEntry(..), CtxAction(..), Hint(..), Layout(..), computeLayout, hintItems, hintLayout)
import Cmedit.FileXfer
import Cmedit.FileOps (OpMode(..), emptyProgress)
import Cmedit.Inflate (inflateDyn)
import Cmedit.Input (ByteSource(..), nextKey, stretchWaits, xferEscWaitMs)
import Cmedit.Types
import Cmedit.XferEngine

fileXferSpec :: (String -> Bool -> IO ()) -> IO ()
fileXferSpec check = do
  codecTests check
  base64Tests check
  pathTests check
  pasteTests check
  gatingTests check
  zlibTests check
  parserTests check
  stallTests check
  hubTests check
  engineTests check

------------------------------------------------------------------------------
-- Codec

codecTests :: (String -> Bool -> IO ()) -> IO ()
codecTests check = do
  let f = (xfc AcFile "s1") { xFid = "f1", xName = "/tmp/x", xSize = 3, xPerm = 420, xMtime = 5 }
  check "xfer codec: a file command in the spec's key order, base64 name, no padding"
    (encodeXfc f == "ac=file;id=s1;fid=f1;mod=5;prm=420;sz=3;n=L3RtcC94")
  check "xfer codec: the OSC frame is ESC ] 5113 ; ... ESC \\"
    (xfcOsc (xfc AcSend "a") == "\x1b]5113;ac=send;id=a\x1b\\")
  let samples =
        [ f
        , (xfc AcData "s") { xFid = "f2", xData = BS.pack [0 .. 255] }
        , (xfc AcEndData "s") { xFid = "f2", xData = "" }
        , (xfc AcFile "s") { xFt = FtDirectory, xName = "~/D\xe9j\xe0 vu/\x65e5\x672c" }
        , (xfc AcFile "s") { xZip = ZZlib, xName = "a;b=c" }
        , (xfc AcStatus "s") { xStatus = "EPERM:User refused the transfer" }
        , (xfc AcReceive "s") { xSize = 2 }
        , (xfc AcFile "s") { xFt = FtSymlink, xParent = "7", xStatus = "8" }
        , (xfc AcFile "s") { xMtime = 1796869186692655038 }
        , (xfc AcCancel "s") , (xfc AcFinish "s") ]
  check "xfer codec: commands round-trip" (all (\c -> decodeXfc (encodeXfc c) == Right c) samples)
  -- the spec's own example, padded as in the spec, and unpadded as kitty sends
  let ex = decodeXfc "ac=send;id=test;n=c29tZWZpbGU=;sz=3;d=AQID"
      ex2 = decodeXfc "ac=send;id=test;n=c29tZWZpbGU;sz=3;d=AQID"
  check "xfer codec: the spec's example decodes (padded and not)"
    (ex == ex2 && fmap xName ex == Right "somefile" && fmap xData ex == Right (BS.pack [1, 2, 3])
     && fmap xSize ex == Right 3)
  check "xfer codec: unknown keys are ignored"
    (fmap xStatus (decodeXfc "ac=status;id=x;zz=12;pw=AAAA;st=T0s") == Right "OK")
  check "xfer codec: a safe string is filtered to its alphabet"
    (encodeXfc (xfc AcSend "a b;c") == "ac=send;id=abc")
  let bad = [ "", "id=x", "ac=bogus;id=x", "ac=file;sz=12a", "ac=file;sz=1234567890123456789012", "ac=file;mod=9999999999999999999"
            , "ac=file;n=@@@", "ac=file;n=" <> b64Encode (BS.pack [0xff, 0xfe]), "ac=file;ft=pipe"
            , "ac=data;d=A", "ac=file;id=" <> BS.replicate 300 0x61
            , "ac=data;d=" <> BS.replicate (maxXfcPayload + 10) 0x41 ]
  rs <- mapM (\b -> try (evaluate (either (const True) (const False) (decodeXfc b)))) bad
  check "xfer codec: malformed replies are Left, never an exception"
    (all (\r -> case r of Right True -> True; _ -> False) (rs :: [Either SomeException Bool]))
  check "xfer codec: status values"
    (xfcStatus "OK" == StOk && xfcStatus "STARTED" == StStarted && xfcStatus "PROGRESS" == StProgress
     && xfcStatus "CANCELED" == StCanceled
     && xfcStatus "EPERM:User refused the transfer" == StErr "EPERM" "User refused the transfer"
     && xfcStatus "ENOENT: Does not exist" == StErr "ENOENT" "Does not exist"
     && xfcStatus "Some error occurred" == StErr "" "Some error occurred")
  check "xfer codec: negative integers decode"
    (fmap xSize (decodeXfc "ac=status;sz=-1") == Right (-1))

------------------------------------------------------------------------------
-- Base64

base64Tests :: (String -> Bool -> IO ()) -> IO ()
base64Tests check = do
  let samples = [ BS.pack (take n (cycle [0, 7, 255, 128, 61, 43])) | n <- [0 .. 20] ]
  check "xfer b64: round trip at every length mod 3" (all (\b -> b64Decode (b64Encode b) == Just b) samples)
  check "xfer b64: never padded on the way out" (not (any (BS.elem 61 . b64Encode) samples))
  check "xfer b64: padding is accepted" (b64Decode "QQ==" == Just "A" && b64Decode "QUI=" == Just "AB")
  check "xfer b64: bad bytes and a dangling sextet are rejected"
    (isNothing (b64Decode "QQ$=") && isNothing (b64Decode "Q") && isNothing (b64Decode "QUJDR"))
  check "xfer b64: a bad byte in each position of a full group is rejected"
    (all (\i -> isNothing (b64Decode (BS.concat ["QUJD", BS.take i "QUJD", "$", BS.drop (i + 1) "QUJD"]))) [0 .. 3])
  check "xfer b64: a bad byte in a two-character tail is rejected"
    (isNothing (b64Decode "QUJDQ$") && isNothing (b64Decode "QUJD$Q"))
  check "xfer b64: NUL, high bytes, whitespace and newlines are rejected"
    (all (isNothing . b64Decode) ["QU\0D", BS.pack [0x51, 0x55, 0x80, 0x44], "QU JD", "QUJD\nQUJD", "QUJD\r\n"])
  check "xfer b64: an interior = is rejected" (isNothing (b64Decode "QQ=Q") && isNothing (b64Decode "QQ==QUJD"))
  check "xfer b64: non-zero trailing bits are accepted and dropped"
    (b64Decode "QR" == Just "A" && b64Decode "QUJ" == Just "AB")
  check "xfer b64: empty input is empty" (b64Decode "" == Just "")
  check "xfer b64: padding alone decodes to nothing (as before, and as Python's base64)"
    (b64Decode "====" == Just "" && b64Decode "==" == Just "")
  check "xfer b64: a multi-group round trip of every byte value"
    (let big = BS.pack (concat (replicate 16 [0 .. 255])) in b64Decode (b64Encode big) == Just big)

------------------------------------------------------------------------------
-- Paths

pathTests :: (String -> Bool -> IO ()) -> IO ()
pathTests check = do
  check "xfer paths: base names of terminal paths"
    (remoteBaseName "/home/u/a.txt" == "a.txt" && remoteBaseName "/home/u/dir/" == "dir"
     && remoteBaseName "x" == "x" && remoteBaseName "/" == "")
  check "xfer paths: names from the terminal must be one safe component"
    (safeEntryName "a.txt" == Just "a.txt" && safeEntryName "my file" == Just "my file"
     && all (isNothing . safeEntryName) ["", ".", "..", "a/b", "a\\b", "a\0b", "a\nb", replicate 256 'x'])
  check "xfer paths: a multi-byte name over 255 bytes is refused"
    (isNothing (safeEntryName (replicate 100 '\x65e5')))
  check "xfer paths: download destinations normalise"
    (remoteDest "~/Downloads/" == Right "~/Downloads" && remoteDest "Downloads" == Right "~/Downloads"
     && remoteDest " /tmp/x// " == Right "/tmp/x" && remoteDest "~" == Right "~" && remoteDest "/" == Right "/"
     && either (const True) (const False) (remoteDest "   ")
     && either (const True) (const False) (remoteDest "a\nb"))
  check "xfer paths: join" (joinRemote "~/D" "a" == "~/D/a" && joinRemote "/" "a" == "/a")

------------------------------------------------------------------------------
-- Dropped files

pasteTests :: (String -> Bool -> IO ()) -> IO ()
pasteTests check = do
  check "xfer paste: one absolute path" (parsePastePaths "/home/u/a.txt" == Just ["/home/u/a.txt"])
  check "xfer paste: quoted paths, several"
    (parsePastePaths "'/home/u/My File.txt' '/home/u/b.png' " == Just ["/home/u/My File.txt", "/home/u/b.png"])
  check "xfer paste: double quotes and backslash escapes"
    (parsePastePaths "\"/a/x \\\"y\\\".txt\" /b/My\\ File" == Just ["/a/x \"y\".txt", "/b/My File"])
  check "xfer paste: file:// URIs, percent-encoded, one per line"
    (parsePastePaths "file:///home/u/My%20File.txt\r\nfile://host/home/u/b%C3%A9.png\n"
       == Just ["/home/u/My File.txt", "/home/u/b\xe9.png"])
  check "xfer paste: several lines are raw paths first (kitty's drop), quotes and all"
    (parsePastePaths "/a/x 'y'.txt\n/b/c d" == Just ["/a/x 'y'.txt", "/b/c d"])
  check "xfer paste: quoted paths one per line still parse"
    (parsePastePaths "'/a b'\n'/c'" == Just ["/a b", "/c"])
  check "xfer paste: an unquoted path with spaces is one path"
    (parsePastePaths "/home/u/My File.txt" == Just ["/home/u/My File.txt"])
  check "xfer paste: text that is not absolute paths is no drop"
    (all (isNothing . parsePastePaths)
       ["hello world", "relative/path", "", "   ", "/", "/a \x1b[31m", "~/a.txt"])
  check "xfer paste: more than the cap is no drop"
    (isNothing (parsePastePaths (T.unlines (replicate (maxDropPaths + 1) "/a")))
     && isNothing (parsePastePaths (T.unwords (replicate (maxDropPaths + 1) "'/a'"))))
  check "xfer paste: the upload dialog's list keeps ~ and relative paths"
    (parsePathList "~/a 'b c' file:///x%41" == Right ["~/a", "b c", "/xA"])
  check "xfer paste: an unclosed quote is an error"
    (either (const True) (const False) (parsePathList "'abc"))
  check "xfer paste: percent decoding leaves a stray % alone" (percentDecode "/a%2/b%zz%41" == "/a%2/b%zzA")

------------------------------------------------------------------------------
-- Gating

gatingTests :: (String -> Bool -> IO ()) -> IO ()
gatingTests check = do
  check "xfer gate: kitty 0.30 and later"
    (all supportsFileTransfer ["kitty(0.30.0)", "kitty(0.35.2)", "kitty(1.0.0)", "Kitty(0.40.1)"])
  check "xfer gate: older kitty, other terminals, junk"
    (not (any supportsFileTransfer
       ["kitty(0.29.2)", "kitty(0.24.0)", "kitty(0.23.9)", "kitty(0.9.1)", "WezTerm 20240203", "tmux 3.4", "xterm(390)", "ghostty 1.1.0"
       , "kitty", "kitty()", "kitty(abc)", "kitty(0.)", "kitty(99999.1)", ""]))
  check "xfer gate: off until the driver says so" (not (xferAvailable (newEditor (40, 120) defaultConfig)))

------------------------------------------------------------------------------
-- Streamed zlib

zlibTests :: (String -> Bool -> IO ()) -> IO ()
zlibTests check = do
  let text = BC.pack (concat [ "line " ++ show i ++ " of the transfer test\n" | i <- [1 :: Int .. 6000] ])
      noise = BS.pack (take 70000 (map fromIntegral (iterate (\x -> (x * 1103515245 + 12345) `mod` 2147483648) (7 :: Integer))))
      stream input = let pieces = chunk zPieceSize input
                         (zs, outs) = foldl (\(z, acc) p -> let (z', o) = zFeed z p in (z', o : acc)) (zStart, []) pieces
                     in BS.concat (reverse outs) <> zFinish zs
      ok input = let z = stream input
                     trailer = BS.drop (BS.length z - 4) z
                     ad = adler32 input
                 in inflateDyn z 2 (BS.length input + 10) == Right input
                    && trailer == BS.pack [fromIntegral (ad `div` 16777216), fromIntegral (ad `div` 65536), fromIntegral (ad `div` 256), fromIntegral ad]
  check "xfer zlib: compressible text, many pieces, inflates back" (ok text)
  check "xfer zlib: compresses text" (BS.length (stream text) * 3 < BS.length text)
  check "xfer zlib: noise goes stored and inflates back" (ok noise && BS.length (stream noise) < BS.length noise + 64)
  check "xfer zlib: an empty stream is valid" (ok BS.empty)
  check "xfer zlib: mixed content" (ok (BS.concat [text, noise, text]))

chunk :: Int -> BS.ByteString -> [BS.ByteString]
chunk n b | BS.null b = [] | otherwise = let (h, t) = BS.splitAt n b in h : chunk n t

------------------------------------------------------------------------------
-- The reply parser

listSrc :: [Word8] -> IO ByteSource
listSrc ws = do
  ref <- newIORef (BS.pack ws)
  let next = do
        b <- readIORef ref
        case BS.uncons b of
          Just (w, rest) -> writeIORef ref rest >> pure (Just w)
          Nothing -> pure Nothing
      chunkF = do
        b <- readIORef ref
        writeIORef ref BS.empty
        pure b
      pushBack b = modifyIORef' ref (b <>)
  pure (ByteSource next (const next) chunkF pushBack)

-- A source that hands out at most k bytes per bulk read.
smallChunkSrc :: Int -> [Word8] -> IO ByteSource
smallChunkSrc k ws = do
  src <- listSrc ws
  ref <- newIORef ()
  let chunkF = do
        b <- srcChunk src
        let (h, t) = BS.splitAt k b
        srcPushBack src t
        readIORef ref >> pure h
  pure src { srcChunk = chunkF }

bytesOf :: BS.ByteString -> [Word8]
bytesOf = BS.unpack

parserTests :: (String -> Bool -> IO ()) -> IO ()
parserTests check = do
  let payload = encodeXfc ((xfc AcData "s") { xFid = "f1", xData = BS.replicate 4096 0xAB })
      st = "\x1b]5113;" <> payload <> "\x1b\\"
  src <- listSrc (bytesOf (st <> "a"))
  k1 <- nextKey src
  k2 <- nextKey src
  check "xfer parse: an OSC 5113 reply is a TrFileTransfer with its payload, the next key intact"
    (k1 == KReply (TrFileTransfer payload) && k2 == KChar 'a')
  src2 <- listSrc (bytesOf ("\x1b]5113;ac=status;id=x;st=T0s\x07" <> "b"))
  k3 <- nextKey src2
  k4 <- nextKey src2
  check "xfer parse: BEL ends it too" (k3 == KReply (TrFileTransfer "ac=status;id=x;st=T0s") && k4 == KChar 'b')
  src3 <- smallChunkSrc 7 (bytesOf (st <> st <> "c"))
  ks <- mapM (const (nextKey src3)) [1 :: Int .. 3]
  check "xfer parse: replies split across reads, back to back"
    (ks == [KReply (TrFileTransfer payload), KReply (TrFileTransfer payload), KChar 'c'])
  src4 <- listSrc (bytesOf ("\x1b]52;c;aGk=\x07" <> "d"))
  k5 <- nextKey src4
  k6 <- nextKey src4
  check "xfer parse: another OSC starting with 5 is unaffected"
    (case k5 of KUnknown (_ : _) -> True; _ -> False) >> check "xfer parse: ... and the next key survives" (k6 == KChar 'd')
  src5 <- listSrc (bytesOf ("\x1b]5113;" <> BS.replicate 70000 0x41 <> "\x1b\\" <> "e"))
  k7 <- nextKey src5
  k8 <- nextKey src5
  check "xfer parse: an oversized reply is dropped whole (never the EOF sentinel)"
    ((case k7 of KUnknown (_ : _) -> True; _ -> False) && k8 == KChar 'e')
  src6 <- listSrc (bytesOf ("\x1b]5113;ac=status\x1b[A"))
  k9 <- nextKey src6
  k10 <- nextKey src6
  check "xfer parse: an ESC that is not ST ends it and starts the next key"
    ((case k9 of KUnknown (_ : _) -> True; _ -> False) && k10 == KArrow DUp noMods)

-- A source where the byte at @at@ arrives @ms@ late: a wait shorter than
-- that misses it (and time moves on), as over a slow link.
stallSrc :: Int -> Int -> [Word8] -> IO ByteSource
stallSrc at ms ws = do
  src <- listSrc ws
  pos <- newIORef (0 :: Int)
  passed <- newIORef False
  let step r = do
        case r of
          Just _ -> modifyIORef' pos (+ 1)
          Nothing -> pure ()
        pure r
      nextTO t = do
        i <- readIORef pos
        p <- readIORef passed
        if i == at && not p
          then do writeIORef passed True
                  if t >= ms then srcNext src >>= step else pure Nothing
          else srcNext src >>= step
  pure src { srcNext = srcNext src >>= step, srcNextTimeout = nextTO }

stallTests :: (String -> Bool -> IO ()) -> IO ()
stallTests check = do
  let bytes = bytesOf "\x1b]5113;ac=status;id=x;st=T0s\x1b\\"
  k1 <- stallSrc 1 100 bytes >>= nextKey
  k2 <- stallSrc 1 100 bytes >>= nextKey . stretchWaits (pure True) xferEscWaitMs
  k3 <- stallSrc 1 100 bytes >>= nextKey . stretchWaits (pure False) xferEscWaitMs
  check "xfer parse: a stall after a reply's ESC reads as Esc on its own (the hazard)" (k1 == KEsc)
  check "xfer parse: while a transfer is live the ESC waits longer and the reply survives"
    (k2 == KReply (TrFileTransfer "ac=status;id=x;st=T0s"))
  check "xfer parse: and only then" (k3 == KEsc)

------------------------------------------------------------------------------
-- The hub

listing :: [(FilePath, Bool, Maybe Integer)]
listing =
  [ ("/w/proj/src", True, Nothing)
  , ("/w/proj/README.md", False, Just 120)
  , ("/w/proj/main.hs", False, Just 4000) ]

viewEd :: Bool -> Editor
viewEd ok =
  let base = setXferCaps ok (setCellPx (10, 20) (setGfxCaps True False False (newEditor (40, 120) defaultConfig)))
      (ed1, _) = openFolderView "/w/proj" base
  in dirViewLoaded "/w/proj" listing ed1

labelsOf :: Editor -> [T.Text]
labelsOf ed = maybe [] (\cm -> [ l | CtxItem l _ _ <- cxEntries cm ]) (edCtxMenu ed)

runRow :: CtxAction -> Editor -> (Editor, [Effect])
runRow act ed = case edCtxMenu ed of
  Just cm -> case [ i | (i, CtxItem _ _ a) <- zip [0 :: Int ..] (cxEntries cm), a == act ] of
    (i : _) -> update KEnter ed { edCtxMenu = Just cm { cxSel = i } }
    [] -> (ed, [])
  Nothing -> (ed, [])

hubTests :: (String -> Bool -> IO ()) -> IO ()
hubTests check = do
  let pressE k = fst . update k
      selectP q e = e { edDirView = fmap (DV.dvSelectPath q) (edDirView e) }
      onTile ok = pressE (KFn 10 shiftOnly) (selectP "/w/proj/README.md" (viewEd ok))
      dl = "Download to This Computer\x2026"
  check "xfer hub: no transfer rows on a terminal without the protocol"
    (not (any (T.isInfixOf "Computer") (labelsOf (onTile False))))
  check "xfer hub: a file tile offers Download"
    (dl `elem` labelsOf (onTile True))
  let onFolder = pressE (KFn 10 shiftOnly) (selectP "/w/proj/src" (viewEd True))
  check "xfer hub: a folder tile offers Download and Upload into Folder"
    (dl `elem` labelsOf onFolder && "Upload into Folder\x2026" `elem` labelsOf onFolder)
  -- the download dialog, remembered folder
  let (edD, _) = runRow CxDownload (onTile True)
      dlg = edDialog edD
  check "xfer hub: Download asks where, seeded with ~/Downloads/"
    (fmap dlgKind dlg == Just DKXferDownload && fmap (fieldValue 0) dlg == Just "~/Downloads/")
  let typed = foldl (flip pressE) edD (map KChar "Desktop")
      (edD2, effs) = update KEnter typed
  check "xfer hub: confirming sends the tile to the folder typed"
    (any (\case EffXferDownload ["/w/proj/README.md"] "~/Desktop" -> True; _ -> False) effs)
  check "xfer hub: the folder is remembered for the session" (xuDest (edXfer edD2) == "Desktop")
  -- upload from the folder tile
  let (edU, _) = runRow CxUpload onFolder
      typedU = foldl (flip pressE) edU (map KChar "~/a.png 'b c.txt'")
      (_, effsU) = update KEnter typedU
  check "xfer hub: Upload into Folder receives into that folder"
    (any (\case EffXferUpload ["~/a.png", "b c.txt"] "/w/proj/src" -> True; _ -> False) effsU)
  -- busy: Cancel Transfer; Esc cancels
  let isCancel = \case EffXferCancel -> True; _ -> False
      busy = xferStarted "Starting" (viewEd True)
      (_, effsEsc) = update KEsc busy
  check "xfer hub: while a transfer runs Esc cancels it" (any isCancel effsEsc)
  check "xfer hub: and the menu offers Cancel Transfer"
    ("Cancel Transfer" `elem` labelsOf (pressE (KFn 10 shiftOnly) (selectP "/w/proj/README.md" busy)))
  let marked = pressE (KCtrlChar 'a') busy
      (edM, effsM) = update KEsc marked
  check "xfer hub: Esc clears marks before it cancels"
    (maybe False ((> 1) . DV.dvMarkCount) (edDirView marked)
     && not (any isCancel effsM) && maybe False ((== 0) . DV.dvMarkCount) (edDirView edM))
  check "xfer hub: progress shows while busy, the end clears it"
    (edStatus (xferStatus "Downloading 1/1" busy) == "Downloading 1/1"
     && not (xuBusy (edXfer (xferDone True "Done" busy))) && edStatus (xferStatus "x" (viewEd True)) /= "x")
  -- dropped files
  let (_, effsP) = update (KPaste "'/Users/me/a b.png' /Users/me/c.txt") (viewEd True)
      (_, effsP0) = update (KPaste "/Users/me/a.png") (viewEd False)
      (_, effsT) = update (KPaste "just some text") (viewEd True)
  check "xfer hub: a paste of absolute paths asks the driver about them"
    (any (\case EffXferDropCheck ["/Users/me/a b.png", "/Users/me/c.txt"] "/w/proj" -> True; _ -> False) effsP)
  let isDrop = \case EffXferDropCheck _ _ -> True; _ -> False
  check "xfer hub: not without the protocol, not for plain text" (not (any isDrop effsP0) && not (any isDrop effsT))
  let offered = xferDropOffer ["/Users/me/a.png"] "/w/proj" (viewEd True)
      (_, effsO) = update KEnter offered
  check "xfer hub: the drop offer is a confirmation that uploads"
    (fmap dlgKind (edDialog offered) == Just DKXferDrop
     && any (\case EffXferUpload ["/Users/me/a.png"] "/w/proj" -> True; _ -> False) effsO)
  let offer2 = xferDropOffer ["/Users/me/a.png", "/Users/me/Photos"] "/w/proj" (viewEd True)
      msgOf e = maybe "" dlgMessage (edDialog e)
  check "xfer hub: the drop offer counts items (a dropped path may be a folder)"
    ("Upload 2 items here?" `T.isPrefixOf` msgOf offer2 && "Upload 1 item here?" `T.isPrefixOf` msgOf offered)
  let (edC, effsC) = update KEsc offered
  check "xfer hub: Esc on the offer uploads nothing" (null effsC && null (xuDrop (edXfer edC)))
  -- the hint is a button: a click on it is Esc through dispatchKey
  let lo = computeLayout busy
      stop = [ c | (c, _, h) <- hintLayout (loCols lo) (hintItems busy), hintLabel h == "StopTransfer" ]
      clickAt c = KMouse (MouseEvent MBLeft c (loHintRow lo) True False noMods 1 Nothing)
  case stop of
    (c : _) -> do
      let (edH, effsH) = update (clickAt (c + 1)) busy
      check "xfer hub: clicking Esc StopTransfer cancels" (any isCancel effsH && xuCancelling (edXfer edH))
      let (_, effsH2) = update KEsc edH
      check "xfer hub: once cancelling, Esc is Esc again (and the hint is gone)"
        (not (any isCancel effsH2) && "StopTransfer" `notElem` map hintLabel (hintItems edH))
    [] -> check "xfer hub: the StopTransfer hint shows while a transfer runs" False
  -- an upload's stop lands after the file arriving now: the hint says so
  let upBusy = xferStartedAs True "Starting" (viewEd True)
      (_, effsUp) = update KEsc upBusy
  check "xfer hub: during an upload the hint is StopAfterFile, and Esc still cancels"
    ("StopAfterFile" `elem` map hintLabel (hintItems upBusy) && "StopTransfer" `notElem` map hintLabel (hintItems upBusy)
     && any isCancel effsUp)
  check "xfer hub: the upload flag ends with the session"
    (not (xuUpload (edXfer (xferDone True "done" upBusy))))
  -- Esc in a text document is the document's
  let textBusy = xferStarted "Starting" (setXferCaps True (newEditor (40, 120) defaultConfig))
      (_, effsTxt) = update KEsc textBusy
  check "xfer hub: Esc in a text document never cancels the transfer"
    (not (any isCancel effsTxt) && "StopTransfer" `notElem` map hintLabel (hintItems textBusy))
  -- quitting asks, then cancels
  let (edQ, effsQ0) = update (KCtrlChar 'q') busy
      (edQ2, effsQ) = update KEnter edQ
  check "xfer hub: quitting while a transfer runs asks first"
    (fmap dlgKind (edDialog edQ) == Just DKXferQuit && not (any isCancel effsQ0) && not (edQuit edQ))
  check "xfer hub: Quit cancels the transfer and quits" (any isCancel effsQ && edQuit edQ2)
  let (edQ3, _) = update KEsc edQ
  check "xfer hub: Cancel keeps both" (not (edQuit edQ3) && xuBusy (edXfer edQ3))
  workTests check busy (viewEd True)

-- | A move or copy (plan 0050) and a transfer running together: one Esc
-- order, one stop button, one quit question.
workTests :: (String -> Bool -> IO ()) -> Editor -> Editor -> IO ()
workTests check busy idle = do
  let pressE k = fst . update k
      isXCancel = \case EffXferCancel -> True; _ -> False
      isOpCancel = \case EffCancelFileOp _ -> True; _ -> False
      run = FileOpRun 7 OpCopy emptyProgress False
      both = busy { edFileOp = Just run }
      opOnly = idle { edFileOp = Just run }
      escHints e = [ hintLabel h | h <- hintItems e, hintKey h == "Esc" ]
      labelsAt e = labelsOf (pressE (KFn 10 shiftOnly) (selectAt "/w/proj/README.md" e))
      selectAt q e = e { edDirView = fmap (DV.dvSelectPath q) (edDirView e) }
  check "work: with both running Esc goes to the move or copy first"
    (not (xferEscCancels both) && escHints both == ["Stop"])
  let (e1, effs1) = update KEsc both
  check "work: the first Esc stops the run, not the transfer"
    (any isOpCancel effs1 && not (any isXCancel effs1) && not (xuCancelling (edXfer e1)))
  check "work: then the hint names the transfer" (escHints e1 == ["StopTransfer"] && xferEscCancels e1)
  let (e2, effs2) = update KEsc e1
  check "work: the second Esc stops the transfer"
    (any isXCancel effs2 && not (any isOpCancel effs2) && xuCancelling (edXfer e2))
  check "work: a third Esc stops nothing more"
    (let (_, effs3) = update KEsc e2 in not (any isXCancel effs3) && not (any isOpCancel effs3))
  -- the path field takes its Esc first
  let pf = pressE (KCtrlChar 'l') e1
      (pfE, effsPf) = update KEsc pf
  check "work: the path field takes Esc before the transfer"
    (not (xferEscCancels pf) && not (any isXCancel effsPf)
     && maybe False (isNothing . DV.dvPathField) (edDirView pfE))
  -- the explorer: run, then transfer, then leave
  let inExp = (explorerStart "/w/proj" listing both) { edFocus = FExplorer }
      (x1, fx1) = update KEsc inExp
      (x2, fx2) = update KEsc x1
  check "work: in the explorer the run stops first, then the transfer"
    (any isOpCancel fx1 && not (any isXCancel fx1) && edFocus x1 == FExplorer
     && any isXCancel fx2 && edFocus x2 == FExplorer)
  -- a pasted text into the path field never asks about an upload
  let isDrop = \case EffXferDropCheck _ _ -> True; _ -> False
      (pfP, effsP) = update (KPaste "/Users/me/a.png") (pressE (KCtrlChar 'l') idle)
  check "work: a path pasted into the path field is text, not a drop"
    (not (any isDrop effsP) && maybe False (isJust . DV.dvPathField) (edDirView pfP))
  -- menus: both cancel rows at the top; only the next Esc's row names Esc
  let ls = labelsAt both
      rows = maybe [] (\cm -> [ (l, k) | CtxItem l k _ <- cxEntries cm ])
               (edCtxMenu (pressE (KFn 10 shiftOnly) (selectAt "/w/proj/README.md" both)))
  check "work: the menu starts with Cancel Move or Copy, then Cancel Transfer"
    (take 2 ls == ["Cancel Move or Copy", "Cancel Transfer"]
     && lookup "Cancel Transfer" rows == Just "" && lookup "Cancel Move or Copy" rows == Just "Esc")
  check "work: no transfer rows while one runs; the run alone keeps Download"
    (not (any (T.isPrefixOf "Download") ls) && any (T.isPrefixOf "Download") (labelsAt opOnly))
  -- quit with both: one question, then both stop
  let (q, effsQ0) = update (KCtrlChar 'q') both
      (q2, effsQ) = update KEnter q
  check "work: quitting with both running asks once, naming both"
    (fmap dlgKind (edDialog q) == Just DKConfirmQuitFileOp
     && maybe False (T.isInfixOf "file transfer" . dlgMessage) (edDialog q)
     && not (any isXCancel effsQ0) && not (edQuit q))
  check "work: Stop and Quit cancels the transfer and quits (the exit stops the run)"
    (any isXCancel effsQ && edQuit q2 && isNothing (edDialog q2))
  check "work: Cancel keeps both running"
    (let c = pressE KEsc q in not (edQuit c) && xuBusy (edXfer c) && isJust (edFileOp c))
  check "work: with the transfer already stopping, the run alone is asked about"
    (let (qq, _) = update (KCtrlChar 'q') e2 { edFileOp = Just run }
     in maybe False (not . T.isInfixOf "file transfer" . dlgMessage) (edDialog qq)
        && fmap dlgKind (edDialog qq) == Just DKConfirmQuitFileOp)

------------------------------------------------------------------------------
-- Sessions against a terminal played here

-- The terminal's side, as kitty's file_transmission.py does it, on a scratch
-- "computer" whose home is @ftHome@.
data Fake = Fake
  { ftHome    :: FilePath
  , ftAllow   :: Bool
  , ftListing :: Maybe [Xfc]          -- ^ a hostile listing instead of the real one
  , ftMangle  :: BS.ByteString -> BS.ByteString  -- ^ what it does to an uncompressed file's bytes on the way
  }

fake :: FilePath -> Bool -> Maybe [Xfc] -> Fake
fake h a l = Fake h a l id

data FFile = FFile { ffPath :: FilePath, ffZip :: Bool, ffBuf :: [BS.ByteString], ffType :: FType }

runFake :: Fake -> TQueue Xfc -> TQueue Xfc -> IO ()
runFake fk inQ outQ = do
  cnt <- newIORef (0 :: Int)   -- entry ids are unique across the whole listing, as kitty's are
  run cnt
 where
  run cnt = loop M.empty Nothing
   where
    reply = atomically . writeTQueue outQ
    expand n | "~/" `isPrefixOf` n = ftHome fk </> drop 2 n
             | n == "~" = ftHome fk
             | "/" `isPrefixOf` n = n
             | otherwise = ftHome fk </> n
    st sid fid s = (xfc AcStatus sid) { xFid = fid, xStatus = s }
    loop files sess = do
      c <- atomically (readTQueue inQ)
      let sid = xId c
      case xAc c of
        AcSend -> do
          reply (st sid "" (if ftAllow fk then "OK" else "EPERM:User refused the transfer"))
          loop M.empty (Just (sid, [] :: [Xfc], 0 :: Int))
        AcReceive -> loop M.empty (Just (sid, [], xSize c))
        AcCancel -> reply (st sid "" "CANCELED") >> loop M.empty Nothing
        AcFinish -> loop M.empty Nothing
        AcFile -> case sess of
          Just (s, specs, n) | n > 0 && length specs < n -> do
            let specs' = specs ++ [c]
            when (length specs' == n) $
              if not (ftAllow fk) then reply (st s "" "EPERM:User refused the transfer")
              else do
                reply (st s "" "OK")
                case ftListing fk of
                  Just entries -> mapM_ (\e -> reply e { xId = s }) entries
                  Nothing -> forM_ specs' $ \sp -> listSpec s (xFid sp) (expand (xName sp))
                reply ((st s "" "OK") { xName = ftHome fk })
            loop files (Just (s, specs', n))
          Just (s, _, n) | n > 0 -> do
            -- a request for data: send the file
            let p = xName c
            ok <- if isJust (ftListing fk) then pure True else doesFileExist p
            if not ok then reply (st s (xFid c) "ENOENT:Does not exist") >> loop files sess else do
              -- a hostile terminal serves whatever it listed
              b <- if isJust (ftListing fk) then pure "fine\n" else BS.readFile p
              let body = if xZip c == ZZlib then zstream b else ftMangle fk b
                  cs = if BS.null body then [] else chunk 4096 body
              forM_ (zip [1 :: Int ..] cs) $ \(i, ch) ->
                reply ((xfc (if i == length cs then AcEndData else AcData) s) { xFid = xFid c, xData = ch })
              when (null cs) $ reply ((xfc AcEndData s) { xFid = xFid c })
              loop files sess
          Just (s, _, _) -> do
            let p = expand (xName c)
            isDir <- doesDirectoryExist p
            isFile <- doesFileExist p
            case xFt c of
              FtDirectory -> do
                createDirectoryIfMissing True p
                reply ((st s (xFid c) "OK") { xName = p })
                loop files sess
              _ | isDir && xFt c == FtRegular -> reply (st s (xFid c) "EISDIR:Cannot replace the existing directory") >> loop files sess
              _ -> do
                sz <- if isFile then fromIntegral <$> getFileSize p else pure (-1)
                when (xFt c == FtRegular) $ reply ((st s (xFid c) "STARTED") { xName = p, xSize = sz })
                loop (M.insert (xFid c) (FFile p (xZip c == ZZlib) [] (xFt c)) files) sess
          Nothing -> loop files sess
        _ | xAc c `elem` [AcData, AcEndData], Just (s, _, _) <- sess, Just ff <- M.lookup (xFid c) files -> do
              let ff' = ff { ffBuf = xData c : ffBuf ff }
                  raw = BS.concat (reverse (ffBuf ff'))
                  out = if ffZip ff then either (const BS.empty) id (inflateDyn raw 2 (64 * 1024 * 1024)) else raw
              if xAc c == AcEndData
                then do
                  createDirectoryIfMissing True (takeDirectory (ffPath ff))
                  case ffType ff of
                    FtSymlink -> createFileLink (drop 5 (BC.unpack raw)) (ffPath ff)
                    _ -> BS.writeFile (ffPath ff) out
                  reply ((st s (xFid c) "OK") { xSize = BS.length out })
                  loop (M.delete (xFid c) files) sess
                else do
                  when (BS.length out > 0) $ reply ((st s (xFid c) "PROGRESS") { xSize = BS.length out })
                  loop (M.insert (xFid c) ff' files) sess
        _ -> loop files sess
    zstream b = let (zs, outs) = foldl (\(z, acc) p -> let (z', o) = zFeed z p in (z', o : acc)) (zStart, []) (chunk zPieceSize b)
                in BS.concat (reverse outs) <> zFinish zs
    listSpec s spec p = do
      isDir <- doesDirectoryExist p
      isFile <- doesFileExist p
      let next = atomicModifyIORef' cnt (\k -> (k + 1, show (k + 1)))
          emit parent q ft sz = do
            i <- next
            reply ((xfc AcFile s) { xFid = spec, xStatus = i, xName = q, xFt = ft, xSize = sz, xParent = parent })
            pure i
          walk parent d = do
            ns <- sort <$> listDirectory d
            forM_ ns $ \nm -> do
              let q = d </> nm
              dd <- doesDirectoryExist q
              if dd then emit parent q FtDirectory 0 >>= \i -> walk i q
                    else getFileSize q >>= \sz -> () <$ emit parent q FtRegular (fromIntegral sz)
      if isDir then emit "" p FtDirectory 0 >>= \i -> walk i p
      else if isFile then getFileSize p >>= \sz -> () <$ emit "" p FtRegular (fromIntegral sz)
      else reply (st s spec "ENOENT:Failed to read spec")

-- Run a session against the fake terminal; @cancelAfter@ data replies seen,
-- ask to cancel. Returns the result and the commands the terminal received.
withFake :: Fake -> Maybe Int -> (XferIO -> String -> IO XferResult) -> IO (XferResult, [Xfc])
withFake fk cancelAfter run = do
  toTerm <- newTQueueIO
  fromTerm <- newTQueueIO
  seen <- newIORef []
  cancel <- newTVarIO False
  nData <- newIORef (0 :: Int)
  tid <- forkIO (runFake fk toTerm fromTerm)
  let io = XferIO
        { xioSend = \cs -> forM_ cs $ \c -> do
            -- through the codec both ways, as on the wire
            c' <- case decodeXfc (BS.drop 7 (BS.take (BS.length (xfcOsc c) - 2) (xfcOsc c))) of
              Right v -> pure v
              Left e -> fail ("the engine sent an undecodable command: " ++ e ++ " " ++ show c)
            modifyIORef' seen (c' :)
            atomically (writeTQueue toTerm c')
        , xioRecv = \watch ms -> do
            tv <- registerDelay (ms * 1000)
            r <- atomically $
                   (do cflag <- readTVar cancel; check (watch && cflag); writeTVar cancel False; pure (Just XCancel))
                   `orElse` (Just . XReply <$> readTQueue fromTerm)
                   `orElse` (readTVar tv >>= check >> pure Nothing)
            case r of
              Just (XReply c) | xAc c `elem` [AcData, AcEndData] -> do
                n <- atomicModifyIORef' nData (\k -> (k + 1, k + 1))
                when (Just n == cancelAfter) $ atomically (writeTVar cancel True)
              Just (XReply c) | xAc c == AcStatus, xfcStatus (xStatus c) == StProgress -> do
                n <- atomicModifyIORef' nData (\k -> (k + 1, k + 1))
                when (Just n == cancelAfter) $ atomically (writeTVar cancel True)
              _ -> pure ()
            pure r
        , xioStatus = \_ -> pure ()
        }
  r <- run io "sess-1" `finally` killThread tid
  cmds <- reverse <$> readIORef seen
  pure (r, cmds)

scratchRoot :: IO FilePath
scratchRoot = do
  home <- getHomeDirectory
  pid <- getProcessID
  let d = home </> ".cache" </> "cmedit-work" </> ("xfer-test-" ++ show pid)
  removePathForcibly d
  createDirectoryIfMissing True d
  pure d

pattern' :: Int -> Int -> BS.ByteString
pattern' seed n = BS.pack [ fromIntegral ((i * 31 + seed) `xor` (i `div` 7)) | i <- [0 .. n - 1] ]

readE :: FilePath -> IO (Either SomeException BS.ByteString)
readE p = try (BS.readFile p)

engineTests :: (String -> Bool -> IO ()) -> IO ()
engineTests check = do
  root <- scratchRoot
  (do
    -- "here": the files to download
    let here = root </> "here"
        there = root </> "there"          -- the terminal's computer (its home)
    createDirectoryIfMissing True (here </> "proj" </> "sub")
    createDirectoryIfMissing True (there </> "Downloads")
    let big = BC.pack (concat [ "row " ++ show i ++ ", a line of a big text file\n" | i <- [1 :: Int .. 60000] ])
    BS.writeFile (here </> "a.txt") "alpha\n"
    BS.writeFile (here </> "big.txt") big
    BS.writeFile (here </> "proj" </> "x.bin") (pattern' 3 9000)
    BS.writeFile (here </> "proj" </> "sub" </> "y.txt") ""
    createFileLink "x.bin" (here </> "proj" </> "link")
    BS.writeFile (there </> "Downloads" </> "a.txt") "already there\n"
    let fk = fake there True Nothing
    (r, cmds) <- withFake fk Nothing $ \io sid ->
      runDownload io sid (DownloadReq [here </> "a.txt", here </> "big.txt", here </> "proj"] "~/Downloads")
    got <- mapM readE [ there </> "Downloads" </> "a-copy.txt", there </> "Downloads" </> "a.txt"
                                            , there </> "Downloads" </> "big.txt", there </> "Downloads" </> "proj" </> "x.bin"
                                            , there </> "Downloads" </> "proj" </> "sub" </> "y.txt" ]
    linkT <- try (getSymbolicLinkTarget (there </> "Downloads" </> "proj" </> "link")) :: IO (Either SomeException FilePath)
    check "xfer engine: download succeeds" (xrOk r)
    check "xfer engine: a clash there gets a -copy name, the old file untouched"
      (case got of (Right a : Right old : _) -> a == "alpha\n" && old == "already there\n"; _ -> False)
    check "xfer engine: a big file and a folder tree arrive byte for byte"
      (case got of [_, _, Right b, Right x, Right y] -> b == big && x == pattern' 3 9000 && y == ""; _ -> False)
    check "xfer engine: a link inside a folder goes as a link" (either (const False) (== "x.bin") linkT)
    check "xfer engine: big files are sent compressed in chunks of at most 4096"
      (any (\c -> xZip c == ZZlib) cmds && all (\c -> BS.length (xData c) <= 4096) cmds)
    check "xfer engine: the session ends with finish" (xAc (last cmds) == AcFinish)
    check "xfer engine: the message says where" ("~/Downloads" `T.isInfixOf` xrMsg r)

    -- declined
    (rN, cmdsN) <- withFake (fake there False Nothing) Nothing $ \io sid ->
      runDownload io sid (DownloadReq [here </> "a.txt"] "~/Downloads")
    check "xfer engine: a declined download says so and sends nothing more"
      (not (xrOk rN) && "refused" `T.isInfixOf` xrMsg rN && map xAc cmdsN == [AcSend])

    -- upload into a folder with a clash
    let into = root </> "into"
    createDirectoryIfMissing True into
    createDirectoryIfMissing True (there </> "docs" </> "inner")
    BS.writeFile (there </> "docs" </> "r.txt") "report\n"
    BS.writeFile (there </> "docs" </> "inner" </> "s.txt") (pattern' 9 20000)
    BS.writeFile (there </> "photo.jpg") (pattern' 5 120000)
    BS.writeFile (into </> "photo.jpg") "mine\n"
    (rU, _) <- withFake fk Nothing $ \io sid ->
      runUpload io sid (UploadReq ["~/photo.jpg", "docs", "~/missing.txt"] into)
    gotU <- mapM readE [ into </> "photo.jpg", into </> "photo-copy.jpg"
                                             , into </> "docs" </> "r.txt", into </> "docs" </> "inner" </> "s.txt" ]
    leftovers <- filter (".cmedit-part" `isInfixOf`) <$> listDirectory into
    check "xfer engine: upload keeps the local file and lands the new one beside it"
      (case gotU of (Right a : Right b : _) -> a == "mine\n" && b == pattern' 5 120000; _ -> False)
    check "xfer engine: a folder arrives with everything in it"
      (case gotU of [_, _, Right r1, Right s1] -> r1 == "report\n" && s1 == pattern' 9 20000; _ -> False)
    check "xfer engine: a path the terminal lacks is reported, the rest still lands"
      (not (xrOk rU) && "missing.txt" `T.isInfixOf` xrMsg rU && xrRefresh rU == [into])
    check "xfer engine: no temporaries left behind" (null leftovers)

    -- cancel mid-upload of a big file: nothing under its name, no temporary
    BS.writeFile (there </> "huge.bin") (pattern' 1 (3 * 1024 * 1024))
    let into2 = root </> "into2"
    createDirectoryIfMissing True into2
    (rC, cmdsC) <- withFake fk (Just 20) $ \io sid -> runUpload io sid (UploadReq ["~/huge.bin"] into2)
    lsC <- listDirectory into2
    check "xfer engine: cancel mid-upload sends cancel and leaves nothing"
      (not (xrOk rC) && "cancel" `T.isInfixOf` T.toLower (xrMsg rC) && AcCancel `elem` map xAc cmdsC && null lsC)

    -- cancel mid-download
    (rD, cmdsD) <- withFake fk (Just 5) $ \io sid ->
      runDownload io sid (DownloadReq [here </> "big.txt"] "~/Elsewhere")
    check "xfer engine: cancel mid-download sends cancel"
      (not (xrOk rD) && AcCancel `elem` map xAc cmdsD && AcFinish `notElem` map xAc cmdsD)

    -- a hostile listing: nothing escapes the folder
    let into3 = root </> "into3"
    createDirectoryIfMissing True into3
    BS.writeFile (there </> "ok.txt") "fine\n"
    let ent i par nm ft = (xfc AcFile "") { xFid = "0", xStatus = i, xParent = par, xName = nm, xFt = ft, xSize = 5 }
        hostile = [ ent "1" "" (there </> "ok.txt") FtRegular
                  , ent "2" "" "/etc/.." FtDirectory
                  , ent "3" "" "../../escape.txt" FtRegular
                  , ent "4" "1" "/x/child.txt" FtRegular        -- parent is a file
                  , ent "5" "99" "/x/orphan.txt" FtRegular      -- unknown parent
                  , ent "6" "" "a\\b" FtRegular
                  , ent "7" "" "/x/sl" FtSymlink
                  , ent "8" "" ("/x/" ++ replicate 5000 'a') FtRegular ]   -- past the spec's 4096 bytes
    (rH, _) <- withFake (fake there True (Just hostile)) Nothing $ \io sid ->
      runUpload io sid (UploadReq ["x"] into3)
    lsH <- listDirectory into3
    escaped <- or <$> mapM doesPathExist [root </> "escape.txt", takeDirectory root </> "escape.txt"]
    check "xfer engine: a hostile listing writes only safe names inside the folder"
      (sort lsH == ["escape.txt", "ok.txt"] && not escaped)
    check "xfer engine: and says what it skipped" ("skipped" `T.isInfixOf` xrMsg rH)

    -- uncompressed uploads are checked against the listed size
    BS.writeFile (there </> "small.bin") (pattern' 7 3000)
    let into4 = root </> "into4"
    createDirectoryIfMissing True into4
    (rS, _) <- withFake (fake there True Nothing) { ftMangle = BS.take 1000 } Nothing $ \io sid ->
      runUpload io sid (UploadReq ["~/small.bin"] into4)
    ls4 <- listDirectory into4
    check "xfer engine: an upload that arrives short fails and leaves nothing"
      (not (xrOk rS) && "incomplete" `T.isInfixOf` xrMsg rS && null ls4)
    (rL, cmdsL) <- withFake (fake there True Nothing) { ftMangle = (<> BS.replicate 5000 0) } Nothing $ \io sid ->
      runUpload io sid (UploadReq ["~/small.bin"] into4)
    ls4' <- listDirectory into4
    check "xfer engine: more data than listed stops the session at once, nothing on disk"
      (not (xrOk rL) && "more of small.bin" `T.isInfixOf` xrMsg rL && AcCancel `elem` map xAc cmdsL && null ls4')

    -- a dangling link here is a taken name
    let into5 = root </> "into5"
    createDirectoryIfMissing True into5
    createFileLink (root </> "nowhere") (into5 </> "photo.jpg")
    (rT, _) <- withFake fk Nothing $ \io sid -> runUpload io sid (UploadReq ["~/photo.jpg"] into5)
    isLink <- pathIsSymbolicLink (into5 </> "photo.jpg")
    gotT <- readE (into5 </> "photo-copy.jpg")
    check "xfer engine: a dangling link keeps its name; the upload goes beside it"
      (xrOk rT && isLink && either (const False) (== pattern' 5 120000) gotT)

    -- an unreadable file is never announced there
    BS.writeFile (here </> "secret.txt") "s\n"
    p0 <- getPermissions (here </> "secret.txt")
    setPermissions (here </> "secret.txt") (setOwnerReadable False p0)
    canRead <- either (const False) (const True) <$> readE (here </> "secret.txt")
    (rR, cmdsR) <- withFake fk Nothing $ \io sid ->
      runDownload io sid (DownloadReq [here </> "secret.txt", here </> "a.txt"] "~/D2")
    secretThere <- doesPathExist (there </> "D2" </> "secret.txt")
    aThere <- readE (there </> "D2" </> "a.txt")
    setPermissions (here </> "secret.txt") p0
    unless canRead $
      check "xfer engine: an unreadable file is reported and nothing of it is made there"
        (not (xrOk rR) && "secret.txt" `T.isInfixOf` xrMsg rR && not secretThere
         -- (only the name probe, which creates nothing, ever names it)
         && not (any (\c -> xAc c == AcFile && "secret" `isInfixOf` xName c && "f" `isPrefixOf` xFid c) cmdsR)
         && either (const False) (== "alpha\n") aThere)
    ) `finally` removePathForcibly root
