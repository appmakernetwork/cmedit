-- STUB (plan 0046): replaced by the leaf package at merge.
{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | Placeholder for the key encoder (package PTY): printable keys, Enter,
-- Backspace, Tab, Esc, Ctrl+letters, Alt+keys, arrows and the editing keys,
-- in their legacy forms. The export list is the contract's; the file is
-- overwritten when the real package is merged.
module Cmedit.VtKeys
  ( encodeKey
  , encodeMouse
  , encodePaste
  , encodeFocus
  ) where

import qualified Data.ByteString as BS
import qualified Data.ByteString.Char8 as BC
import Data.Char (ord)
import Data.Text (Text)
import qualified Data.Text as T
import qualified Data.Text.Encoding as TE

import Cmedit.TermTypes
import Cmedit.Types

encodeKey :: VtModes -> Key -> Maybe BS.ByteString
encodeKey m k = case k of
  KChar c       -> Just (utf8 c)
  KEnter        -> Just (if vmNewline m then "\r\n" else "\r")
  KModEnter     -> Just "\r"
  KTab          -> Just "\t"
  KBackTab      -> Just "\ESC[Z"
  KBackspace    -> Just "\DEL"
  KEsc          -> Just "\ESC"
  KCtrlChar c
    | c >= 'a' && c <= 'z' -> Just (BS.singleton (fromIntegral (ord c - 0x60)))
    | c == ' ' || c == '@' || c == '`' || c == '2' -> Just (BS.singleton 0)
    | c `elem` ("[\\]^_" :: String) -> Just (BS.singleton (fromIntegral (ord c - 0x40)))
    | c == '/' -> Just (BS.singleton 0x1f)
    | otherwise -> Nothing
  KCtrlShiftChar c | c >= 'a' && c <= 'z' -> Just (BS.singleton (fromIntegral (ord c - 0x60)))
  KAltChar c    -> Just (BS.cons 0x1b (if c == '\DEL' then "\DEL" else utf8 c))
  KArrow d _    -> Just ((if vmAppCursor m then "\ESCO" else "\ESC[") <> BC.singleton (arrow d))
  KHome _       -> Just "\ESC[H"
  KEnd _        -> Just "\ESC[F"
  KPageUp _     -> Just "\ESC[5~"
  KPageDown _   -> Just "\ESC[6~"
  KInsert _     -> Just "\ESC[2~"
  KDelete _     -> Just "\ESC[3~"
  KFn n _ | n >= 1 && n <= 4 -> Just ("\ESCO" <> BC.singleton ("PQRS" !! (n - 1)))
          | otherwise -> lookup n [(5, "\ESC[15~"), (6, "\ESC[17~"), (7, "\ESC[18~"), (8, "\ESC[19~")
                                  , (9, "\ESC[20~"), (10, "\ESC[21~"), (11, "\ESC[23~"), (12, "\ESC[24~")]
  _             -> Nothing
  where
    arrow DUp = 'A'; arrow DDown = 'B'; arrow DRight = 'C'; arrow DLeft = 'D'
    utf8 c = TE.encodeUtf8 (T.singleton c)

encodeMouse :: VtModes -> MouseEvent -> Maybe BS.ByteString
encodeMouse _ _ = Nothing

encodePaste :: VtModes -> Text -> BS.ByteString
encodePaste m t =
  let body = TE.encodeUtf8 (T.filter (\c -> c /= '\ESC' && not (c >= '\x80' && c < '\xa0')) t)
  in if vmBracketedPaste m then "\ESC[200~" <> body <> "\ESC[201~" else body

encodeFocus :: VtModes -> Bool -> Maybe BS.ByteString
encodeFocus m f
  | vmFocusEvents m = Just (if f then "\ESC[I" else "\ESC[O")
  | otherwise = Nothing
