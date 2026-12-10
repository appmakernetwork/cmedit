{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | xterm-compatible key, mouse, paste and focus encoders for the integrated
-- terminal panel (plan 0046). Pure; driven entirely by 'VtModes'.
module Cmedit.VtKeys
  ( encodeKey
  , encodeMouse
  , encodePaste
  , encodeFocus
  ) where

import Data.Bits ((.&.))
import qualified Data.ByteString as BS
import qualified Data.ByteString.Char8 as BS8
import Data.Char (chr, ord, toLower)
import Data.Text (Text)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import Data.Word (Word8)

import Cmedit.TermTypes (MouseEnc(..), MouseTrack(..), VtModes(..))
import Cmedit.Types (Dir(..), Key(..), Mods(..), MouseButton(..), MouseEvent(..))

-- | Encode a decoded editor 'Key' into bytes to write to the child PTY under
-- the child's current 'VtModes'. Returns 'Nothing' for keys that have no
-- wire representation ('KResize', 'KFocus', 'KReply', 'KUnknown', etc.).
encodeKey :: VtModes -> Key -> Maybe BS.ByteString
encodeKey modes = \case
  KChar c            -> Just (encodeCharUtf8 c)
  KCtrlChar c        -> Just (encodeCtrl modes c)
  KAltChar c         -> Just (BS.cons 0x1b (encodeCharUtf8 c))
  KCtrlShiftChar c
    | vmKittyFlags modes /= 0 -> Just (csiU (ord (toLower c)) 6)
    | otherwise               -> Just (encodeCtrl modes c)
  KArrow dir mods    -> Just (encodeCursor (vmAppCursor modes) (dirChar dir) mods)
  KHome mods         -> Just (encodeCursor (vmAppCursor modes) 'H' mods)
  KEnd mods          -> Just (encodeCursor (vmAppCursor modes) 'F' mods)
  KInsert mods       -> Just (encodeTilde 2 mods)
  KDelete mods       -> Just (encodeTilde 3 mods)
  KPageUp mods       -> Just (encodeTilde 5 mods)
  KPageDown mods     -> Just (encodeTilde 6 mods)
  KFn n mods         -> encodeFn n mods
  KEnter             -> Just (if vmNewline modes then "\r\n" else "\r")
  KModEnter
    | vmKittyFlags modes /= 0 -> Just "\ESC[13;2u"
    | otherwise               -> Just "\r"
  KTab               -> Just "\t"
  KBackTab           -> Just "\ESC[Z"
  KBackspace         -> Just (BS.singleton 0x7f)
  KEsc
    | (vmKittyFlags modes .&. 1) /= 0 -> Just "\ESC[27u"
    | otherwise                       -> Just (BS.singleton 0x1b)
  KPaste txt          -> Just (encodePaste modes txt)
  KPasteTruncated txt -> Just (encodePaste modes txt)
  KMouse me           -> encodeMouse modes me
  KResize             -> Nothing
  KFocus _            -> Nothing
  KReply _            -> Nothing
  KUnknown _          -> Nothing

-- | Encode a mouse event (0-based coordinates relative to the panel's grid)
-- under the child's tracking and encoding modes.
encodeMouse :: VtModes -> MouseEvent -> Maybe BS.ByteString
encodeMouse modes me = case vmMouse modes of
  MouseOff -> Nothing
  MouseX10
    | mePressed me && not (meDrag me) && meButton me /= MBNone ->
        encodeMouseWire modes me True
    | otherwise -> Nothing
  MouseNormal
    | meDrag me -> Nothing
    | mePressed me && meButton me == MBNone -> Nothing
    | otherwise -> encodeMouseWire modes me False
  MouseButtonEvt
    | meDrag me && meButton me == MBNone -> Nothing
    | not (meDrag me) && mePressed me && meButton me == MBNone -> Nothing
    | otherwise -> encodeMouseWire modes me False
  MouseAnyEvt
    | not (meDrag me) && mePressed me && meButton me == MBNone -> Nothing
    | otherwise -> encodeMouseWire modes me False

-- | Encode pasted text. Under bracketed paste (@?2004@), strips @ESC@ and
-- C1 control code points (@U+0080..U+009F@) so the payload cannot terminate
-- the bracket prematurely, and wraps in @ESC[200~@ .. @ESC[201~@. Without
-- bracketed paste, sends UTF-8 with @LF@ mapped to @CR@.
encodePaste :: VtModes -> Text -> BS.ByteString
encodePaste modes txt
  | vmBracketedPaste modes =
      let !clean = T.filter isSafePasteChar txt
      in "\ESC[200~" <> TE.encodeUtf8 clean <> "\ESC[201~"
  | otherwise =
      TE.encodeUtf8 (T.map (\c -> if c == '\n' then '\r' else c) txt)
  where
    isSafePasteChar c = c /= '\x1b' && not (c >= '\x80' && c <= '\x9f')

-- | Encode a focus-in (@True@) or focus-out (@False@) report when @?1004@ is
-- enabled.
encodeFocus :: VtModes -> Bool -> Maybe BS.ByteString
encodeFocus modes focused
  | vmFocusEvents modes = Just (if focused then "\ESC[I" else "\ESC[O")
  | otherwise           = Nothing

------------------------------------------------------------------------------
-- Key encoding helpers

encodeCharUtf8 :: Char -> BS.ByteString
encodeCharUtf8 = TE.encodeUtf8 . T.singleton

encodeCtrl :: VtModes -> Char -> BS.ByteString
encodeCtrl modes c
  | c >= 'a' && c <= 'z' = BS.singleton (fromIntegral (ord c - ord 'a' + 1))
  | c >= 'A' && c <= 'Z' = BS.singleton (fromIntegral (ord c - ord 'A' + 1))
  | otherwise = case c of
      '@'  -> BS.singleton 0x00
      ' '  -> BS.singleton 0x00
      '2'  -> BS.singleton 0x00
      '['  -> BS.singleton 0x1b
      '3'  -> BS.singleton 0x1b
      '\\' -> BS.singleton 0x1c
      '4'  -> BS.singleton 0x1c
      ']'  -> BS.singleton 0x1d
      '5'  -> BS.singleton 0x1d
      '^'  -> BS.singleton 0x1e
      '~'  -> BS.singleton 0x1e
      '6'  -> BS.singleton 0x1e
      '_'  -> BS.singleton 0x1f
      '/'  -> BS.singleton 0x1f
      '7'  -> BS.singleton 0x1f
      '?'  -> BS.singleton 0x7f
      '8'  -> BS.singleton 0x7f
      _ | (vmKittyFlags modes .&. 1) /= 0 -> csiU (ord c) 5
        | otherwise                       -> encodeCharUtf8 c

csiU :: Int -> Int -> BS.ByteString
csiU cp m = BS8.pack ("\ESC[" ++ show cp ++ ";" ++ show m ++ "u")

modParam :: Mods -> Int
modParam m =
  1 + (if modShift m then 1 else 0)
    + (if modAlt   m then 2 else 0)
    + (if modCtrl  m then 4 else 0)

hasAnyMod :: Mods -> Bool
hasAnyMod m = modShift m || modAlt m || modCtrl m

dirChar :: Dir -> Char
dirChar = \case
  DUp    -> 'A'
  DDown  -> 'B'
  DRight -> 'C'
  DLeft  -> 'D'

encodeCursor :: Bool -> Char -> Mods -> BS.ByteString
encodeCursor appCursor ch mods
  | hasAnyMod mods = BS8.pack ("\ESC[1;" ++ show (modParam mods) ++ [ch])
  | appCursor      = BS8.pack ['\ESC', 'O', ch]
  | otherwise      = BS8.pack ['\ESC', '[', ch]

encodeTilde :: Int -> Mods -> BS.ByteString
encodeTilde code mods
  | hasAnyMod mods = BS8.pack ("\ESC[" ++ show code ++ ";" ++ show (modParam mods) ++ "~")
  | otherwise      = BS8.pack ("\ESC[" ++ show code ++ "~")

encodeFn :: Int -> Mods -> Maybe BS.ByteString
encodeFn n mods = case n of
  1  -> Just (ss3Fn 'P')
  2  -> Just (ss3Fn 'Q')
  3  -> Just (ss3Fn 'R')
  4  -> Just (ss3Fn 'S')
  5  -> Just (encodeTilde 15 mods)
  6  -> Just (encodeTilde 17 mods)
  7  -> Just (encodeTilde 18 mods)
  8  -> Just (encodeTilde 19 mods)
  9  -> Just (encodeTilde 20 mods)
  10 -> Just (encodeTilde 21 mods)
  11 -> Just (encodeTilde 23 mods)
  12 -> Just (encodeTilde 24 mods)
  _  -> Nothing
  where
    ss3Fn ch
      | hasAnyMod mods = BS8.pack ("\ESC[1;" ++ show (modParam mods) ++ [ch])
      | otherwise      = BS8.pack ['\ESC', 'O', ch]

------------------------------------------------------------------------------
-- Mouse encoding helpers

encodeMouseWire :: VtModes -> MouseEvent -> Bool -> Maybe BS.ByteString
encodeMouseWire modes me stripMods =
  let !isRelease = not (mePressed me) && not (meDrag me)
      !dragBit   = if meDrag me then 32 else 0
      !modBits   = if stripMods then 0 else mouseModBits (meMods me)
      !baseBtn   = mouseButtonCode (meButton me)
      !cbSgr     = baseBtn + dragBit + modBits
      !cbLegacy  = (if isRelease then 3 else baseBtn) + dragBit + modBits
      !cx        = meCol me + 1
      !cy        = meRow me + 1
  in case vmMouseEnc modes of
       EncDefault
         | cx >= 1 && cx <= 223 && cy >= 1 && cy <= 223 && cbLegacy + 32 <= 255 ->
             Just (BS.pack [0x1b, 0x5b, 0x4d, byte32 cbLegacy, byte32 cx, byte32 cy])
         | otherwise -> Nothing
       EncUtf8
         | cx >= 1 && cx <= 2015 && cy >= 1 && cy <= 2015 && cbLegacy + 32 <= 2047 ->
             Just ("\ESC[M" <> utf8Coord (cbLegacy + 32) <> utf8Coord (cx + 32) <> utf8Coord (cy + 32))
         | otherwise -> Nothing
       EncSgr
         | cx >= 1 && cy >= 1 ->
             Just (sgrPacket cbSgr cx cy isRelease)
         | otherwise -> Nothing
       EncUrxvt
         | cx >= 1 && cy >= 1 ->
             Just (BS8.pack ("\ESC[" ++ show (cbLegacy + 32) ++ ";" ++ show cx ++ ";" ++ show cy ++ "M"))
         | otherwise -> Nothing
       EncSgrPixels ->
         let !(px, py) = case mePx me of
                           Just (x, y) -> (x + 1, y + 1)
                           Nothing     -> (cx, cy)
         in if px >= 1 && py >= 1
              then Just (sgrPacket cbSgr px py isRelease)
              else Nothing

byte32 :: Int -> Word8
byte32 n = fromIntegral (n + 32)

utf8Coord :: Int -> BS.ByteString
utf8Coord n = TE.encodeUtf8 (T.singleton (chr n))

sgrPacket :: Int -> Int -> Int -> Bool -> BS.ByteString
sgrPacket cb x y isRel =
  BS8.pack ("\ESC[<" ++ show cb ++ ";" ++ show x ++ ";" ++ show y ++ [if isRel then 'm' else 'M'])

mouseButtonCode :: MouseButton -> Int
mouseButtonCode = \case
  MBLeft       -> 0
  MBMiddle     -> 1
  MBRight      -> 2
  MBNone       -> 3
  MBWheelUp    -> 64
  MBWheelDown  -> 65
  MBWheelLeft  -> 66
  MBWheelRight -> 67
  MBBack       -> 128
  MBForward    -> 129

mouseModBits :: Mods -> Int
mouseModBits m =
  (if modShift m then 4  else 0)
  + (if modAlt m then 8  else 0)
  + (if modCtrl m then 16 else 0)
