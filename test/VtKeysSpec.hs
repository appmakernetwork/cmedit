{-# LANGUAGE OverloadedStrings #-}
-- | Byte-exact table-driven unit tests for "Cmedit.VtKeys": key, mouse,
-- bracketed-paste and focus-event encoders across VT modes.
module VtKeysSpec (vtKeysSpec) where

import qualified Data.ByteString as BS
import qualified Data.Text as T

import Cmedit.TermTypes
import Cmedit.Types
import Cmedit.VtKeys

vtKeysSpec :: (String -> Bool -> IO ()) -> IO ()
vtKeysSpec check = do
  keyTests check
  mouseTests check
  pasteTests check
  focusTests check

m0 :: VtModes
m0 = defaultVtModes

mApp :: VtModes
mApp = m0 { vmAppCursor = True }

mKitty :: VtModes
mKitty = m0 { vmKittyFlags = 1 }

modsOf :: Bool -> Bool -> Bool -> Mods
modsOf = Mods

keyTests :: (String -> Bool -> IO ()) -> IO ()
keyTests check = do
  let cases :: [(String, VtModes, Key, Maybe BS.ByteString)]
      cases =
        [ -- Printable ASCII & UTF-8
          ("char ascii a", m0, KChar 'a', Just "a")
        , ("char space", m0, KChar ' ', Just " ")
        , ("char utf8 e-acute", m0, KChar '\xe9', Just "\xc3\xa9")
        , ("char utf8 CJK", m0, KChar '\x4e2d', Just "\xe4\xb8\xad")
        , ("char utf8 emoji", m0, KChar '\x1f389', Just "\xf0\x9f\x8e\x89")

          -- KCtrlChar: letters, symbols, xterm legacy digits
        , ("ctrl-a", m0, KCtrlChar 'a', Just "\x01")
        , ("ctrl-c", m0, KCtrlChar 'c', Just "\x03")
        , ("ctrl-z", m0, KCtrlChar 'z', Just "\x1a")
        , ("ctrl-A", m0, KCtrlChar 'A', Just "\x01")
        , ("ctrl-Z", m0, KCtrlChar 'Z', Just "\x1a")
        , ("ctrl-@", m0, KCtrlChar '@', Just "\x00")
        , ("ctrl-space", m0, KCtrlChar ' ', Just "\x00")
        , ("ctrl-2", m0, KCtrlChar '2', Just "\x00")
        , ("ctrl-[", m0, KCtrlChar '[', Just "\x1b")
        , ("ctrl-3", m0, KCtrlChar '3', Just "\x1b")
        , ("ctrl-\\", m0, KCtrlChar '\\', Just "\x1c")
        , ("ctrl-4", m0, KCtrlChar '4', Just "\x1c")
        , ("ctrl-]", m0, KCtrlChar ']', Just "\x1d")
        , ("ctrl-5", m0, KCtrlChar '5', Just "\x1d")
        , ("ctrl-^", m0, KCtrlChar '^', Just "\x1e")
        , ("ctrl-6", m0, KCtrlChar '6', Just "\x1e")
        , ("ctrl-_", m0, KCtrlChar '_', Just "\x1f")
        , ("ctrl-/", m0, KCtrlChar '/', Just "\x1f")
        , ("ctrl-7", m0, KCtrlChar '7', Just "\x1f")
        , ("ctrl-?", m0, KCtrlChar '?', Just "\x7f")
        , ("ctrl-8", m0, KCtrlChar '8', Just "\x7f")
        , ("ctrl-0 legacy", m0, KCtrlChar '0', Just "0")
        , ("ctrl-0 kitty", mKitty, KCtrlChar '0', Just "\ESC[48;5u")

          -- KAltChar
        , ("alt-a", m0, KAltChar 'a', Just "\ESCa")
        , ("alt-e-acute", m0, KAltChar '\xe9', Just "\ESC\xc3\xa9")
        , ("alt-del", m0, KAltChar '\DEL', Just "\ESC\x7f")

          -- KCtrlShiftChar
        , ("ctrl-shift-f legacy", m0, KCtrlShiftChar 'f', Just "\x06")
        , ("ctrl-shift-f kitty", mKitty, KCtrlShiftChar 'f', Just "\ESC[102;6u")
        , ("ctrl-shift-F kitty", mKitty, KCtrlShiftChar 'F', Just "\ESC[102;6u")

          -- Arrows: normal, app cursor, and modifiers
        , ("up normal", m0, KArrow DUp noMods, Just "\ESC[A")
        , ("down normal", m0, KArrow DDown noMods, Just "\ESC[B")
        , ("right normal", m0, KArrow DRight noMods, Just "\ESC[C")
        , ("left normal", m0, KArrow DLeft noMods, Just "\ESC[D")
        , ("up app cursor", mApp, KArrow DUp noMods, Just "\ESCOA")
        , ("down app cursor", mApp, KArrow DDown noMods, Just "\ESCOB")
        , ("right app cursor", mApp, KArrow DRight noMods, Just "\ESCOC")
        , ("left app cursor", mApp, KArrow DLeft noMods, Just "\ESCOD")
        , ("up shift", m0, KArrow DUp (modsOf True False False), Just "\ESC[1;2A")
        , ("down alt", m0, KArrow DDown (modsOf False True False), Just "\ESC[1;3B")
        , ("right shift+alt", m0, KArrow DRight (modsOf True True False), Just "\ESC[1;4C")
        , ("left ctrl", m0, KArrow DLeft (modsOf False False True), Just "\ESC[1;5D")
        , ("up ctrl+shift", mApp, KArrow DUp (modsOf True False True), Just "\ESC[1;6A")
        , ("down ctrl+alt", mApp, KArrow DDown (modsOf False True True), Just "\ESC[1;7B")
        , ("right all mods", mApp, KArrow DRight (modsOf True True True), Just "\ESC[1;8C")

          -- Home / End
        , ("home normal", m0, KHome noMods, Just "\ESC[H")
        , ("end normal", m0, KEnd noMods, Just "\ESC[F")
        , ("home app cursor", mApp, KHome noMods, Just "\ESCOH")
        , ("end app cursor", mApp, KEnd noMods, Just "\ESCOF")
        , ("home ctrl", m0, KHome ctrlOnly, Just "\ESC[1;5H")
        , ("end shift app cursor", mApp, KEnd shiftOnly, Just "\ESC[1;2F")

          -- Insert / Delete / PgUp / PgDn
        , ("insert", m0, KInsert noMods, Just "\ESC[2~")
        , ("delete", m0, KDelete noMods, Just "\ESC[3~")
        , ("pageup", m0, KPageUp noMods, Just "\ESC[5~")
        , ("pagedown", m0, KPageDown noMods, Just "\ESC[6~")
        , ("insert shift", m0, KInsert shiftOnly, Just "\ESC[2;2~")
        , ("delete ctrl", m0, KDelete ctrlOnly, Just "\ESC[3;5~")
        , ("pageup alt+ctrl", m0, KPageUp (modsOf False True True), Just "\ESC[5;7~")
        , ("pagedown shift", m0, KPageDown shiftOnly, Just "\ESC[6;2~")

          -- Function keys F1..F12
        , ("F1", m0, KFn 1 noMods, Just "\ESCOP")
        , ("F2", m0, KFn 2 noMods, Just "\ESCOQ")
        , ("F3", m0, KFn 3 noMods, Just "\ESCOR")
        , ("F4", m0, KFn 4 noMods, Just "\ESCOS")
        , ("F1 shift", m0, KFn 1 shiftOnly, Just "\ESC[1;2P")
        , ("F2 ctrl", m0, KFn 2 ctrlOnly, Just "\ESC[1;5Q")
        , ("F3 alt", m0, KFn 3 (modsOf False True False), Just "\ESC[1;3R")
        , ("F4 ctrl+shift", m0, KFn 4 (modsOf True False True), Just "\ESC[1;6S")
        , ("F5", m0, KFn 5 noMods, Just "\ESC[15~")
        , ("F6", m0, KFn 6 noMods, Just "\ESC[17~")
        , ("F7", m0, KFn 7 noMods, Just "\ESC[18~")
        , ("F8", m0, KFn 8 noMods, Just "\ESC[19~")
        , ("F9", m0, KFn 9 noMods, Just "\ESC[20~")
        , ("F10", m0, KFn 10 noMods, Just "\ESC[21~")
        , ("F11", m0, KFn 11 noMods, Just "\ESC[23~")
        , ("F12", m0, KFn 12 noMods, Just "\ESC[24~")
        , ("F5 shift", m0, KFn 5 shiftOnly, Just "\ESC[15;2~")
        , ("F12 ctrl", m0, KFn 12 ctrlOnly, Just "\ESC[24;5~")
        , ("F0 out of range", m0, KFn 0 noMods, Nothing)
        , ("F13 out of range", m0, KFn 13 noMods, Nothing)

          -- Enter, ModEnter, Tab, BackTab, Backspace, Esc
        , ("enter default", m0, KEnter, Just "\r")
        , ("enter LNM", m0 { vmNewline = True }, KEnter, Just "\r\n")
        , ("mod-enter legacy", m0, KModEnter, Just "\r")
        , ("mod-enter kitty", mKitty, KModEnter, Just "\ESC[13;2u")
        , ("tab", m0, KTab, Just "\t")
        , ("backtab", m0, KBackTab, Just "\ESC[Z")
        , ("backspace", m0, KBackspace, Just "\x7f")
        , ("esc legacy", m0, KEsc, Just "\ESC")
        , ("esc kitty disambiguate", mKitty, KEsc, Just "\ESC[27u")
        , ("esc kitty bit2 only", m0 { vmKittyFlags = 2 }, KEsc, Just "\ESC")
        , ("esc kitty bits 1|2", m0 { vmKittyFlags = 3 }, KEsc, Just "\ESC[27u")

          -- Paste / Mouse through encodeKey
        , ("paste via encodeKey", m0 { vmBracketedPaste = True }, KPaste "hi", Just "\ESC[200~hi\ESC[201~")
        , ("paste truncated via encodeKey", m0, KPasteTruncated "a\nb", Just "a\rb")
        , ("mouse via encodeKey off", m0, KMouse (MouseEvent MBLeft 0 0 True False noMods 1 Nothing), Nothing)
        , ("mouse via encodeKey SGR", m0 { vmMouse = MouseNormal, vmMouseEnc = EncSgr }
          , KMouse (MouseEvent MBLeft 0 0 True False noMods 1 Nothing), Just "\ESC[<0;1;1M")

          -- Non-wire keys
        , ("KResize -> Nothing", m0, KResize, Nothing)
        , ("KFocus -> Nothing", m0 { vmFocusEvents = True }, KFocus True, Nothing)
        , ("KReply -> Nothing", m0, KReply (TrDA1 [62]), Nothing)
        , ("KUnknown -> Nothing", m0, KUnknown [0x1b, 0x5b], Nothing)
        ]
  mapM_ (\(lbl, ms, k, want) -> check ("vtkeys: " ++ lbl) (encodeKey ms k == want)) cases

mouseTests :: (String -> Bool -> IO ()) -> IO ()
mouseTests check = do
  let ev b c r p d ms = MouseEvent b c r p d ms 1 Nothing
      mTrack t e = m0 { vmMouse = t, vmMouseEnc = e }
      cases :: [(String, VtModes, MouseEvent, Maybe BS.ByteString)]
      cases =
        [ -- Tracking filters
          ("mouse off drops press", mTrack MouseOff EncSgr, ev MBLeft 0 0 True False noMods, Nothing)
        , ("x10 accepts press, drops mods", mTrack MouseX10 EncDefault
          , ev MBLeft 0 0 True False (modsOf True True True)
          , Just (BS.pack [0x1b, 0x5b, 0x4d, 32, 33, 33]))
        , ("x10 drops release", mTrack MouseX10 EncSgr, ev MBLeft 0 0 False False noMods, Nothing)
        , ("x10 drops drag", mTrack MouseX10 EncSgr, ev MBLeft 0 0 True True noMods, Nothing)
        , ("normal accepts press+release", mTrack MouseNormal EncSgr
          , ev MBRight 4 9 False False noMods, Just "\ESC[<2;5;10m")
        , ("normal drops drag", mTrack MouseNormal EncSgr
          , ev MBLeft 4 9 True True noMods, Nothing)
        , ("button-evt accepts button drag", mTrack MouseButtonEvt EncSgr
          , ev MBLeft 4 9 True True noMods, Just "\ESC[<32;5;10M")
        , ("button-evt drops hover (MBNone)", mTrack MouseButtonEvt EncSgr
          , ev MBNone 4 9 False True noMods, Nothing)
        , ("any-evt accepts hover (MBNone, pressed=False)", mTrack MouseAnyEvt EncSgr
          , ev MBNone 4 9 False True noMods, Just "\ESC[<35;5;10M")

          -- Buttons & modifiers (SGR)
        , ("middle press", mTrack MouseNormal EncSgr
          , ev MBMiddle 1 2 True False noMods, Just "\ESC[<1;2;3M")
        , ("wheel up", mTrack MouseNormal EncSgr
          , ev MBWheelUp 3 4 True False noMods, Just "\ESC[<64;4;5M")
        , ("wheel down", mTrack MouseNormal EncSgr
          , ev MBWheelDown 3 4 True False noMods, Just "\ESC[<65;4;5M")
        , ("wheel left", mTrack MouseNormal EncSgr
          , ev MBWheelLeft 3 4 True False noMods, Just "\ESC[<66;4;5M")
        , ("wheel right", mTrack MouseNormal EncSgr
          , ev MBWheelRight 3 4 True False noMods, Just "\ESC[<67;4;5M")
        , ("back button (8)", mTrack MouseNormal EncSgr
          , ev MBBack 3 4 True False noMods, Just "\ESC[<128;4;5M")
        , ("forward button (9)", mTrack MouseNormal EncSgr
          , ev MBForward 3 4 True False noMods, Just "\ESC[<129;4;5M")
        , ("shift+alt+ctrl left press", mTrack MouseNormal EncSgr
          , ev MBLeft 0 0 True False (modsOf True True True), Just "\ESC[<28;1;1M")

          -- EncDefault (X10 wire format, cap 223)
        , ("default release uses button 3", mTrack MouseNormal EncDefault
          , ev MBRight 5 6 False False noMods
          , Just (BS.pack [0x1b, 0x5b, 0x4d, 35, 38, 39]))
        , ("default max coord 222 (1-based 223)", mTrack MouseNormal EncDefault
          , ev MBLeft 222 222 True False noMods
          , Just (BS.pack [0x1b, 0x5b, 0x4d, 32, 255, 255]))
        , ("default over cap col 223 -> Nothing", mTrack MouseNormal EncDefault
          , ev MBLeft 223 0 True False noMods, Nothing)
        , ("default over cap row 223 -> Nothing", mTrack MouseNormal EncDefault
          , ev MBLeft 0 223 True False noMods, Nothing)

          -- EncUtf8 (1005)
        , ("utf8 small coords", mTrack MouseNormal EncUtf8
          , ev MBLeft 0 0 True False noMods
          , Just (BS.pack [0x1b, 0x5b, 0x4d, 32, 33, 33]))
        , ("utf8 multibyte coords (99, 199)", mTrack MouseNormal EncUtf8
          , ev MBLeft 99 199 True False noMods
          , Just ("\ESC[M " <> "\xc2\x84" <> "\xc3\xa8"))  -- 100+32=132 (0x84), 200+32=232 (0xe8)
        , ("utf8 over cap 2015 -> Nothing", mTrack MouseNormal EncUtf8
          , ev MBLeft 2015 0 True False noMods, Nothing)

          -- EncUrxvt (1015)
        , ("urxvt press", mTrack MouseNormal EncUrxvt
          , ev MBLeft 0 0 True False noMods, Just "\ESC[32;1;1M")
        , ("urxvt release uses 35", mTrack MouseNormal EncUrxvt
          , ev MBRight 9 19 False False noMods, Just "\ESC[35;10;20M")
        , ("urxvt ctrl+left press", mTrack MouseNormal EncUrxvt
          , ev MBLeft 4 5 True False ctrlOnly, Just "\ESC[48;5;6M")

          -- EncSgrPixels (1016)
        , ("sgr-pixels uses mePx when present", mTrack MouseNormal EncSgrPixels
          , MouseEvent MBLeft 3 4 True False noMods 1 (Just (120, 240))
          , Just "\ESC[<0;121;241M")
        , ("sgr-pixels falls back to cells when mePx Nothing", mTrack MouseNormal EncSgrPixels
          , ev MBLeft 3 4 True False noMods, Just "\ESC[<0;4;5M")
        , ("sgr-pixels release", mTrack MouseNormal EncSgrPixels
          , MouseEvent MBRight 3 4 False False noMods 1 (Just (120, 240))
          , Just "\ESC[<2;121;241m")
        ]
  mapM_ (\(lbl, ms, me, want) -> check ("vtkeys mouse: " ++ lbl) (encodeMouse ms me == want)) cases

pasteTests :: (String -> Bool -> IO ()) -> IO ()
pasteTests check = do
  let mBp = m0 { vmBracketedPaste = True }
  check "vtkeys paste: plain maps LF to CR"
    (encodePaste m0 "line1\nline2\n" == "line1\rline2\r")
  check "vtkeys paste: plain preserves UTF-8"
    (encodePaste m0 "caf\xe9" == "caf\xc3\xa9")
  check "vtkeys paste: bracketed wraps in ESC[200~ .. ESC[201~"
    (encodePaste mBp "hello\nworld" == "\ESC[200~hello\nworld\ESC[201~")
  check "vtkeys paste: bracketed strips ESC so payload cannot close bracket"
    (encodePaste mBp "ok\ESC[201~evil" == "\ESC[200~ok[201~evil\ESC[201~")
  check "vtkeys paste: bracketed strips C1 0x80..0x9f (incl. CSI 0x9b) and keeps 0xa0"
    (encodePaste mBp (T.pack ['a', '\x80', '\x9b', '2', '0', '1', '~', '\x9f', '\xa0', 'b'])
      == "\ESC[200~a201~\xc2\xa0\&b\ESC[201~")

focusTests :: (String -> Bool -> IO ()) -> IO ()
focusTests check = do
  let mFoc = m0 { vmFocusEvents = True }
  check "vtkeys focus: off -> Nothing (in)" (encodeFocus m0 True == Nothing)
  check "vtkeys focus: off -> Nothing (out)" (encodeFocus m0 False == Nothing)
  check "vtkeys focus: on -> CSI I (in)" (encodeFocus mFoc True == Just "\ESC[I")
  check "vtkeys focus: on -> CSI O (out)" (encodeFocus mFoc False == Just "\ESC[O")
