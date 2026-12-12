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
  kittyTests check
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

-- | Kitty keyboard flags 1, 2, 4, 8, 16 and their combinations: byte-exact.
kittyTests :: (String -> Bool -> IO ()) -> IO ()
kittyTests check = do
  let k f = m0 { vmKittyFlags = f }
      kApp f = mApp { vmKittyFlags = f }
      cases :: [(String, VtModes, Key, Maybe BS.ByteString)]
      cases =
        [ -- Flag 1: text stays text; every ambiguous key becomes CSI u
          ("1: plain a stays text", k 1, KChar 'a', Just "a")
        , ("1: shifted A stays text", k 1, KChar 'A', Just "A")
        , ("1: ! stays text", k 1, KChar '!', Just "!")
        , ("1: utf8 stays text", k 1, KChar '\xe9', Just "\xc3\xa9")
        , ("1: enter stays CR", k 1, KEnter, Just "\r")
        , ("1: tab stays HT", k 1, KTab, Just "\t")
        , ("1: backspace stays DEL", k 1, KBackspace, Just "\x7f")
        , ("1: ctrl-a", k 1, KCtrlChar 'a', Just "\ESC[97;5u")
        , ("1: ctrl-c (no SIGINT byte)", k 1, KCtrlChar 'c', Just "\ESC[99;5u")
        , ("1: ctrl-A folds to a", k 1, KCtrlChar 'A', Just "\ESC[97;5u")
        , ("1: ctrl-space", k 1, KCtrlChar ' ', Just "\ESC[32;5u")
        , ("1: ctrl-[ is not Esc", k 1, KCtrlChar '[', Just "\ESC[91;5u")
        , ("1: ctrl-\\", k 1, KCtrlChar '\\', Just "\ESC[92;5u")
        , ("1: ctrl-/", k 1, KCtrlChar '/', Just "\ESC[47;5u")
        , ("1: ctrl-2", k 1, KCtrlChar '2', Just "\ESC[50;5u")
        , ("1: ctrl-shift-`", k 1, KCtrlShiftChar '`', Just "\ESC[96;6u")
        , ("1: alt-a", k 1, KAltChar 'a', Just "\ESC[97;3u")
        , ("1: alt-A is alt+shift+a", k 1, KAltChar 'A', Just "\ESC[97;4u")
        , ("1: alt-.", k 1, KAltChar '.', Just "\ESC[46;3u")
        , ("1: alt-e-acute", k 1, KAltChar '\xe9', Just "\ESC[233;3u")
        , ("1: alt-backspace", k 1, KAltChar '\DEL', Just "\ESC[127;3u")
        , ("1: ESC + C0 is ctrl+alt", k 1, KAltChar '\x1c', Just "\ESC[92;7u")
        , ("1: ctrl-tab", k 1, KCtrlTab, Just "\ESC[9;5u")
        , ("1: shift-tab", k 1, KBackTab, Just "\ESC[9;2u")
        , ("1: mod-enter", k 1, KModEnter, Just "\ESC[13;2u")
        , ("1: esc", k 1, KEsc, Just "\ESC[27u")
        , ("1: up ignores DECCKM", kApp 1, KArrow DUp noMods, Just "\ESC[A")
        , ("1: home ignores DECCKM", kApp 1, KHome noMods, Just "\ESC[H")
        , ("1: ctrl-left", k 1, KArrow DLeft ctrlOnly, Just "\ESC[1;5D")
        , ("1: end shift", k 1, KEnd shiftOnly, Just "\ESC[1;2F")
        , ("1: delete", k 1, KDelete noMods, Just "\ESC[3~")
        , ("1: pageup ctrl", k 1, KPageUp ctrlOnly, Just "\ESC[5;5~")
        , ("1: F1 is CSI P", k 1, KFn 1 noMods, Just "\ESC[P")
        , ("1: F2 shift", k 1, KFn 2 shiftOnly, Just "\ESC[1;2Q")
        , ("1: F3 is CSI 13~", k 1, KFn 3 noMods, Just "\ESC[13~")
        , ("1: F3 ctrl is CSI 13;5~", k 1, KFn 3 ctrlOnly, Just "\ESC[13;5~")
        , ("1: F4", k 1, KFn 4 noMods, Just "\ESC[S")
        , ("1: F5 unchanged", k 1, KFn 5 noMods, Just "\ESC[15~")
        , ("1: F12 alt", k 1, KFn 12 (modsOf False True False), Just "\ESC[24;3~")
        , ("1: F13 private code", k 1, KFn 13 noMods, Just "\ESC[57376u")
        , ("1: F35 ctrl", k 1, KFn 35 ctrlOnly, Just "\ESC[57398;5u")
        , ("1: F36 none", k 1, KFn 36 noMods, Nothing)
        , ("1: paste unchanged", k 1, KPaste "x\ny", Just "x\ry")

          -- Flag 2 alone: presses are legacy bytes (no event field)
        , ("2: ctrl-a legacy", k 2, KCtrlChar 'a', Just "\x01")
        , ("2: up app cursor legacy", kApp 2, KArrow DUp noMods, Just "\ESCOA")
        , ("2: F1 legacy", k 2, KFn 1 noMods, Just "\ESCOP")
        , ("1|2: ctrl-a press has no event type", k 3, KCtrlChar 'a', Just "\ESC[97;5u")

          -- Flag 4 alone does nothing; with 1 it adds shifted keys
        , ("4: ctrl-shift-f legacy", k 4, KCtrlShiftChar 'f', Just "\x06")
        , ("1|4: ctrl-shift-f", k 5, KCtrlShiftChar 'f', Just "\ESC[102:70;6u")
        , ("1|4: alt-A", k 5, KAltChar 'A', Just "\ESC[97:65;4u")
        , ("1|4: alt-a has no alternate", k 5, KAltChar 'a', Just "\ESC[97;3u")
        , ("1|4: ctrl-shift-` has no alternate", k 5, KCtrlShiftChar '`', Just "\ESC[96;6u")
        , ("1|4: A stays text", k 5, KChar 'A', Just "A")

          -- Flag 8: every key an escape code
        , ("8: a", k 8, KChar 'a', Just "\ESC[97u")
        , ("1|8: a", k 9, KChar 'a', Just "\ESC[97u")
        , ("1|8: A is shift+a", k 9, KChar 'A', Just "\ESC[97;2u")
        , ("1|8: !", k 9, KChar '!', Just "\ESC[33u")
        , ("1|8: space", k 9, KChar ' ', Just "\ESC[32u")
        , ("1|8: e-acute", k 9, KChar '\xe9', Just "\ESC[233u")
        , ("1|8: E-acute is shift+e-acute", k 9, KChar '\xc9', Just "\ESC[233;2u")
        , ("1|8: emoji", k 9, KChar '\x1f389', Just "\ESC[127881u")
        , ("1|8: enter", k 9, KEnter, Just "\ESC[13u")
        , ("1|8: enter under LNM", (k 9) { vmNewline = True }, KEnter, Just "\ESC[13u")
        , ("1|8: tab", k 9, KTab, Just "\ESC[9u")
        , ("1|8: backspace", k 9, KBackspace, Just "\ESC[127u")
        , ("1|8: esc", k 9, KEsc, Just "\ESC[27u")
        , ("1|8: ctrl-a", k 9, KCtrlChar 'a', Just "\ESC[97;5u")
        , ("8: esc (implies disambiguate)", k 8, KEsc, Just "\ESC[27u")
        , ("8: up app cursor", kApp 8, KArrow DUp noMods, Just "\ESC[A")

          -- Flag 16 adds the text, only to keys that type it, only under 8
        , ("1|16: a stays text", k 17, KChar 'a', Just "a")
        , ("1|8|16: a", k 25, KChar 'a', Just "\ESC[97;;97u")
        , ("1|8|16: A", k 25, KChar 'A', Just "\ESC[97;2;65u")
        , ("1|8|16: e-acute", k 25, KChar '\xe9', Just "\ESC[233;;233u")
        , ("1|8|16: ctrl-a has no text", k 25, KCtrlChar 'a', Just "\ESC[97;5u")
        , ("1|8|16: alt-a has no text", k 25, KAltChar 'a', Just "\ESC[97;3u")
        , ("1|8|16: enter has no text", k 25, KEnter, Just "\ESC[13u")

          -- All flags
        , ("31: a", k 31, KChar 'a', Just "\ESC[97;;97u")
        , ("31: A", k 31, KChar 'A', Just "\ESC[97:65;2;65u")
        , ("31: !", k 31, KChar '!', Just "\ESC[33;;33u")
        , ("31: ctrl-shift-f", k 31, KCtrlShiftChar 'f', Just "\ESC[102:70;6u")
        , ("31: alt-A", k 31, KAltChar 'A', Just "\ESC[97:65;4u")
        , ("31: shift-tab", k 31, KBackTab, Just "\ESC[9;2u")
        , ("31: right ctrl+shift", k 31, KArrow DRight (modsOf True False True), Just "\ESC[1;6C")
        , ("31: F3", k 31, KFn 3 noMods, Just "\ESC[13~")
        , ("31: insert", k 31, KInsert noMods, Just "\ESC[2~")
        , ("31: mouse unchanged", (k 31) { vmMouse = MouseNormal, vmMouseEnc = EncSgr }
          , KMouse (MouseEvent MBLeft 0 0 True False noMods 1 Nothing), Just "\ESC[<0;1;1M")
        , ("31: resize", k 31, KResize, Nothing)
        ]
  mapM_ (\(lbl, ms, key, want) -> check ("vtkeys kitty: " ++ lbl) (encodeKey ms key == want)) cases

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
