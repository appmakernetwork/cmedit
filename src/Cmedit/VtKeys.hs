{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | xterm-compatible key, mouse, paste and focus encoders for the integrated
-- terminal panel (plan 0046). Pure; driven entirely by 'VtModes'.
module Cmedit.VtKeys
  ( encodeKey
  , encodeMouse
  , encodePaste
  , encodeFocus
  ) where

import Data.Bits ((.&.), (.|.))
import qualified Data.ByteString as BS
import qualified Data.ByteString.Char8 as BS8
import Data.Char (chr, isAsciiLower, isAsciiUpper, isUpper, ord, toLower, toUpper)
import Data.List (intercalate)
import Data.Text (Text)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE
import Data.Word (Word8)

import Cmedit.TermTypes (MouseEnc(..), MouseTrack(..), VtModes(..))
import Cmedit.Types (Dir(..), Key(..), Mods(..), MouseButton(..), MouseEvent(..))

-- | Encode a decoded editor 'Key' into bytes to write to the child PTY under
-- the child's current 'VtModes'. Returns 'Nothing' for keys that have no
-- wire representation ('KResize', 'KFocus', 'KReply', 'KUnknown', etc.).
--
-- With kitty keyboard flags in force ('vmKittyFlags') a key is reported in
-- the protocol's form when the flags call for it ('kittyKey'); otherwise,
-- and always with flags 0, it gets the legacy xterm bytes.
encodeKey :: VtModes -> Key -> Maybe BS.ByteString
encodeKey modes key = case kittyKey (vmKittyFlags modes) key of
  Just kk -> Just (kittySeq (vmKittyFlags modes) kk)
  Nothing -> legacyKey modes key

legacyKey :: VtModes -> Key -> Maybe BS.ByteString
legacyKey modes = \case
  KChar c            -> Just (encodeCharUtf8 c)
  KCtrlChar c        -> Just (encodeCtrl c)
  KAltChar c         -> Just (BS.cons 0x1b (encodeCharUtf8 c))
  KCtrlShiftChar c   -> Just (encodeCtrl c)
  KArrow dir mods    -> Just (encodeCursor (vmAppCursor modes) (dirChar dir) mods)
  KHome mods         -> Just (encodeCursor (vmAppCursor modes) 'H' mods)
  KEnd mods          -> Just (encodeCursor (vmAppCursor modes) 'F' mods)
  KInsert mods       -> Just (encodeTilde 2 mods)
  KDelete mods       -> Just (encodeTilde 3 mods)
  KPageUp mods       -> Just (encodeTilde 5 mods)
  KPageDown mods     -> Just (encodeTilde 6 mods)
  KFn n mods         -> encodeFn n mods
  KEnter             -> Just (if vmNewline modes then "\r\n" else "\r")
  KModEnter          -> Just "\r"
  KCtrlTab           -> Just "\t"
  KTab               -> Just "\t"
  KBackTab           -> Just "\ESC[Z"
  KBackspace         -> Just (BS.singleton 0x7f)
  KEsc               -> Just (BS.singleton 0x1b)
  KPaste txt          -> Just (encodePaste modes txt)
  KPasteTruncated txt -> Just (encodePaste modes txt)
  KMouse me           -> encodeMouse modes me
  KResize             -> Nothing
  KFocus _            -> Nothing
  KReply _            -> Nothing
  KUnknown _          -> Nothing

------------------------------------------------------------------------------
-- Kitty keyboard protocol
--
-- Flags (https://sw.kovidgoyal.net/kitty/keyboard-protocol/): 1 disambiguate,
-- 2 report event types, 4 report alternate keys, 8 report all keys as escape
-- codes, 16 report associated text. The editor itself learns only key
-- presses (it enables flag 1 alone on the outer terminal), so:
--
-- * every report is a press, whose event type (1) the protocol omits, so
--   flag 2 changes nothing here; "Cmedit.VtScreen" masks it out
--   ('Cmedit.TermTypes.kittyFlagsHonoured') so the query reply never claims
--   the repeat and release events we could not send;
-- * a 'KChar' carries no Shift of its own: an upper-case letter whose
--   lower case maps back to it is taken as Shift+letter (key code the lower
--   case, shifted key the letter); any other character is its own key code
--   with no modifiers, since its unshifted key on the user's layout is
--   unknown (no alternates, no base-layout key);
-- * modifier keys on their own and the keypad's distinct codes are never
--   reported (they arrive folded into ordinary keys), and modifiers the
--   'Key' does not carry (Super, Ctrl with Alt+letter, the modifier on
--   'KModEnter', which is reported as Shift) are unknown.
--
-- Flag 1 (or 8, which implies it) reports Esc, every Ctrl, Alt and
-- Ctrl+Shift combination, modified Enter/Tab/Backspace and Shift+Tab as
-- @CSI code ; mods u@, and the functional keys in the protocol's CSI forms
-- (cursor keys ignore DECCKM; F3 is @CSI 13 ~@, never @CSI R@, which is a
-- cursor position report). Plain and shifted text, and unmodified
-- Enter/Tab/Backspace, stay legacy unless flag 8 is set, which turns those
-- into @CSI code u@ too. Flag 4 adds @:shifted@ to a Shift+letter's code;
-- flag 16 adds a third field with the text a key types (only keys without
-- Ctrl or Alt type text, and text keys are escape codes only under flag 8).

-- | A key as the protocol sees it.
data KittyKey
  = KkText !Int !Int !Int !(Maybe Char)
    -- ^ A text key: key code (unshifted), shifted key (0 when not known or
    -- not shifted), modifier bits, and the text it types (if any).
  | KkFunc !Int !Char !Int
    -- ^ A functional key: number, final byte, modifier bits.

-- Modifier bits (the wire value is 1 + these).
mShift, mAlt, mCtrl :: Int
mShift = 1
mAlt   = 2
mCtrl  = 4

hasFlag :: Int -> Int -> Bool
hasFlag fl b = fl .&. b /= 0

-- | The protocol form of a key under these flags, or 'Nothing' when the key
-- keeps its legacy bytes.
kittyKey :: Int -> Key -> Maybe KittyKey
kittyKey fl key
  | not disamb = Nothing
  | otherwise = case key of
      KChar c | allKeys -> Just (textKey c 0)
      KCtrlChar c       -> Just (ctrlKey c 0)
      KCtrlShiftChar c  -> Just (ctrlShiftKey c)
      KAltChar c
        | c == '\DEL'   -> Just (KkFunc 127 'u' mAlt)
        | c < ' '       -> Just (ctrlKey (chr (ord c + 0x40)) mAlt)  -- ESC + C0: Ctrl+Alt
        | otherwise     -> Just (textKey c mAlt)
      KEnter | allKeys     -> Just (KkFunc 13 'u' 0)
      KModEnter            -> Just (KkFunc 13 'u' mShift)
      KCtrlTab             -> Just (KkFunc 9 'u' mCtrl)
      KTab | allKeys       -> Just (KkFunc 9 'u' 0)
      KBackTab             -> Just (KkFunc 9 'u' mShift)
      KBackspace | allKeys -> Just (KkFunc 127 'u' 0)
      KEsc                 -> Just (KkFunc 27 'u' 0)
      KArrow d m  -> Just (KkFunc 1 (dirChar d) (modBits m))
      KHome m     -> Just (KkFunc 1 'H' (modBits m))
      KEnd m      -> Just (KkFunc 1 'F' (modBits m))
      KInsert m   -> Just (KkFunc 2 '~' (modBits m))
      KDelete m   -> Just (KkFunc 3 '~' (modBits m))
      KPageUp m   -> Just (KkFunc 5 '~' (modBits m))
      KPageDown m -> Just (KkFunc 6 '~' (modBits m))
      KFn n m     -> (\(num, fin) -> KkFunc num fin (modBits m)) <$> kittyFn n
      _           -> Nothing
  where
    disamb  = hasFlag fl 9
    allKeys = hasFlag fl 8

-- | A typed character with extra modifiers (Alt): an upper-case letter is
-- Shift+its lower case. Only an unmodified (or Shift-only) key types text.
textKey :: Char -> Int -> KittyKey
textKey c extra
  | shiftedLetter c = KkText (ord (toLower c)) (ord c) (extra .|. mShift) txt
  | otherwise       = KkText (ord c) 0 extra txt
  where
    txt | extra == 0 = Just c
        | otherwise  = Nothing

-- An upper-case letter whose lower case maps back to it (so Shift is the
-- only difference); excludes title case and one-way mappings.
shiftedLetter :: Char -> Bool
shiftedLetter c = isUpper c && toLower c /= c && toUpper (toLower c) == c

-- | Ctrl+character (plus extra modifiers). Upper-case ASCII folds to lower
-- case, as 'KCtrlChar' means the unshifted key.
ctrlKey :: Char -> Int -> KittyKey
ctrlKey c extra = KkText (ord (asciiLower c)) 0 (mCtrl .|. extra) Nothing

-- | Ctrl+Shift+letter (or @`@): the shifted key is known for letters only.
ctrlShiftKey :: Char -> KittyKey
ctrlShiftKey c = KkText (ord lc) shifted (mCtrl .|. mShift) Nothing
  where
    lc = asciiLower c
    shifted | isAsciiLower lc = ord (toUpper lc)
            | otherwise       = 0

asciiLower :: Char -> Char
asciiLower c | isAsciiUpper c = toLower c
             | otherwise      = c

modBits :: Mods -> Int
modBits m = modParam m - 1

-- | The protocol's number and final byte for F1..F35 (F13 and up have
-- private-use codes 57376..57398).
kittyFn :: Int -> Maybe (Int, Char)
kittyFn n = case n of
  1  -> Just (1, 'P')
  2  -> Just (1, 'Q')
  3  -> Just (13, '~')
  4  -> Just (1, 'S')
  5  -> Just (15, '~')
  6  -> Just (17, '~')
  7  -> Just (18, '~')
  8  -> Just (19, '~')
  9  -> Just (20, '~')
  10 -> Just (21, '~')
  11 -> Just (23, '~')
  12 -> Just (24, '~')
  _ | n >= 13 && n <= 35 -> Just (57376 + n - 13, 'u')
    | otherwise          -> Nothing

-- | Serialise: @CSI code[:shifted] ; mods ; text u@, empty trailing fields
-- dropped and an empty middle field kept (@CSI 97;;97u@); a functional key
-- numbered 1 with no modifiers drops the number (@CSI A@, @CSI P@).
kittySeq :: Int -> KittyKey -> BS.ByteString
kittySeq fl = \case
  KkFunc num fin mods ->
    BS8.pack ("\ESC[" ++ (if num == 1 && mods == 0 then "" else show num)
              ++ (if mods /= 0 then ";" ++ show (mods + 1) else "") ++ [fin])
  KkText code shifted mods txt ->
    let alt   | hasFlag fl 4 && shifted /= 0 && mods .&. mShift /= 0 && shifted /= code
                  = ":" ++ show shifted
              | otherwise = ""
        txtCps = case txt of
          Just c | hasFlag fl 8 && hasFlag fl 16 ->
            Just (intercalate ":" (map (show . ord) (T.unpack (T.singleton c))))
          _ -> Nothing
        modF  = if mods /= 0 then show (mods + 1) else ""
        rest  = case txtCps of
          Just t  -> ";" ++ modF ++ ";" ++ t
          Nothing | mods /= 0 -> ";" ++ modF
                  | otherwise -> ""
    in BS8.pack ("\ESC[" ++ show code ++ alt ++ rest ++ "u")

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

encodeCtrl :: Char -> BS.ByteString
encodeCtrl c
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
      _    -> encodeCharUtf8 c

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
