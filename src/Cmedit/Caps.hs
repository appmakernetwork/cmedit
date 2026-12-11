{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | Terminal capability tracking. The driver sends a burst of queries at
-- startup ("Cmedit.Ansi"); the input parser decodes the replies to
-- 'TermReply' values; this module folds them into a 'TermCaps' record. It is
-- deliberately pure (imports "Cmedit.Types" only) so the parsing and the
-- fingerprint policy are unit-testable.
--
-- The guiding rule: every capability defaults to *off*, and a terminal that
-- never answers a query simply keeps the portable behaviour — no feature here
-- may degrade a terminal that stays silent.
module Cmedit.Caps
  ( TermCaps(..)
  , defaultCaps
  , applyReply
  , renderCapsOf
    -- * Reply payload parsing (used by the input parser)
  , parseOscColor
  , parseOscPalette
    -- * Policy helpers
  , isDarkRgb
  , supportsUndercurl
  , supportsKittyAnim
  , supportsFileTransfer
  , repProbeResult
  ) where

import Data.Char (isDigit, isHexDigit, digitToInt, toLower)
import qualified Data.IntMap.Strict as IM
import Data.List (isInfixOf, isPrefixOf)
import Data.Word (Word8)

import Cmedit.Types (TermReply(..), RenderCaps(..))

-- | Everything the driver has learned about the connected terminal.
data TermCaps = TermCaps
  { tcSixel     :: !Bool           -- ^ DA1 advertised sixel graphics (attribute 4).
  , tcKittyGfx  :: !Bool           -- ^ The kitty graphics probe (i=31) came back OK.
  , tcKittyShm  :: !Bool           -- ^ The kitty local-transport probe (i=32) came back OK.
  , tcKittyZlib :: !Bool           -- ^ The kitty zlib-compression probe (i=33) came back OK.
  , tcUndercurl :: !Bool           -- ^ Fingerprinted as understanding SGR colon forms (4:3).
  , tcRep       :: !Bool           -- ^ REP confirmed working by the cursor-position probe.
  , tcVersion   :: !(Maybe String) -- ^ XTVERSION reply, for the fingerprint and diagnostics.
  , tcPixelMouse :: !Bool          -- ^ DECRQM said the terminal can switch SGR-Pixels mouse reports (mode 1016: state 1 or 2), so image edit mode may ask for them.
  , tcPalette   :: !(IM.IntMap (Word8, Word8, Word8)) -- ^ ANSI palette replies (OSC 4, indices 0..15).
  } deriving (Eq, Show)

defaultCaps :: TermCaps
defaultCaps = TermCaps
  { tcSixel     = False
  , tcKittyGfx  = False
  , tcKittyShm  = False
  , tcKittyZlib = False
  , tcUndercurl = False
  , tcRep       = False
  , tcVersion   = Nothing
  , tcPixelMouse = False
  , tcPalette   = IM.empty
  }

-- | Fold one terminal reply into the capability record. Replies that carry
-- state for the editor rather than the emitter (background colour, pixel
-- sizes) are handled by the driver separately; they leave the caps untouched.
applyReply :: TermReply -> TermCaps -> TermCaps
applyReply rep caps = case rep of
  TrDA1 ps        -> caps { tcSixel = tcSixel caps || 4 `elem` ps }
  TrTermVersion v -> caps { tcVersion   = Just v
                          , tcUndercurl = tcUndercurl caps || supportsUndercurl v }
  TrKittyGfx ok   -> caps { tcKittyGfx  = ok }
  TrKittyShm ok   -> caps { tcKittyShm  = ok }
  TrKittyZlib ok  -> caps { tcKittyZlib = ok }
  -- DECRPM states: 0 not recognised, 1 set, 2 reset, 3 permanently set,
  -- 4 permanently reset. Only 1 and 2 mean the mode can be switched, which
  -- is what image edit mode does: 4 can never be set, and 3 would be a
  -- terminal that always reports pixels (switching it off would not work
  -- either), so both count as unsupported. (The reader thread follows
  -- these replies on its own, as the fence for a switch: 'pixelMouseStep'.)
  TrDecrqm 1016 st -> caps { tcPixelMouse = st == 1 || st == 2 }
  TrCursorPos r c -> case repProbeResult r c of
                       Just ok -> caps { tcRep = ok }
                       Nothing -> caps
  TrPaletteColor i r g b
    | i >= 0 && i <= 15 -> caps { tcPalette = IM.insert i (r, g, b) (tcPalette caps) }
    | otherwise         -> caps
  _               -> caps

-- | The slice of 'TermCaps' the pure escape emitter needs.
renderCapsOf :: TermCaps -> RenderCaps
renderCapsOf caps = RenderCaps { rcUndercurl = tcUndercurl caps
                               , rcRep       = tcRep caps }

------------------------------------------------------------------------------
-- OSC colour replies

-- | Parse an OSC 10/11 colour payload. Terminals answer with XParseColor
-- syntax — most commonly @rgb:RRRR/GGGG/BBBB@ with 1–4 hex digits per
-- channel — and occasionally @#RRGGBB@. Each channel is scaled to 8 bits.
parseOscColor :: String -> Maybe (Word8, Word8, Word8)
parseOscColor s0
  | "rgb:" `isPrefixOf` s0 =
      case splitOn '/' (drop 4 s0) of
        [r, g, b] -> (,,) <$> chan r <*> chan g <*> chan b
        _         -> Nothing
  | ('#' : r1 : r2 : g1 : g2 : b1 : b2 : []) <- s0
  , all isHexDigit [r1, r2, g1, g2, b1, b2] =
      let byte a b = fromIntegral (digitToInt a * 16 + digitToInt b)
      in Just (byte r1 r2, byte g1 g2, byte b1 b2)
  | otherwise = Nothing
  where
    chan ds
      | n >= 1 && n <= 4 && all isHexDigit ds =
          -- Scale an n-digit channel to 8 bits: v / (16^n - 1) * 255.
          let v = foldl (\a c -> a * 16 + digitToInt c) 0 ds
              m = 16 ^ n - 1
          in Just (fromIntegral ((v * 255 + m `div` 2) `div` m))
      | otherwise = Nothing
      where n = length ds

-- | Parse an OSC 4 palette reply payload (the part after @"4;"@):
-- @<idx>;<colour>@, accepting only ANSI indices @0..15@ and any colour
-- 'parseOscColor' accepts. Hostile or malformed payloads return 'Nothing',
-- never an exception.
parseOscPalette :: String -> Maybe (Int, Word8, Word8, Word8)
parseOscPalette s = case break (== ';') s of
  (idxStr, ';' : val)
    | not (null idxStr), length idxStr <= 2, all isDigit idxStr ->
        let idx = foldl (\a c -> a * 10 + digitToInt c) 0 idxStr
        in if idx >= 0 && idx <= 15
             then (\(r, g, b) -> (idx, r, g, b)) <$> parseOscColor val
             else Nothing
  _ -> Nothing

splitOn :: Char -> String -> [String]
splitOn sep s = case break (== sep) s of
  (a, _ : rest) -> a : splitOn sep rest
  (a, [])       -> [a]

-- | Is this background colour dark? (Rec. 601 luma against the midpoint.)
isDarkRgb :: Word8 -> Word8 -> Word8 -> Bool
isDarkRgb r g b =
  (299 * fromIntegral r + 587 * fromIntegral g + 114 * fromIntegral b) < (128 * 1000 :: Int)

------------------------------------------------------------------------------
-- Fingerprints and probes

-- | Does this XTVERSION string belong to a terminal known to parse SGR colon
-- sub-parameters (curly underline)? Deliberately a whitelist: a terminal that
-- naively splits @4:3@ on the colon would read it as underline + italic, so
-- the graceful fallback for anything unrecognised is the plain SGR 4 form.
supportsUndercurl :: String -> Bool
supportsUndercurl v =
  let lv = map toLower v
  in any (`isInfixOf` lv)
       ["kitty", "wezterm", "ghostty", "foot", "iterm2", "contour", "vte", "alacritty"
       , "cmedit"]   -- the terminal panel's own emulator (it parses 4:3 and 58)

-- | Does this XTVERSION string belong to a terminal known to implement the
-- kitty graphics *animation* actions (@a=f@ frame upload, @a=a@ run/loop)?
-- Several terminals answer the static kitty-graphics probe (Ghostty, WezTerm,
-- Konsole) but silently drop the animation actions — trusting them to loop
-- an animation freezes it on the root frame. Deliberately a whitelist, like
-- 'supportsUndercurl': anything unrecognised gets the client-driven
-- placement-swap animation instead, which needs only the static protocol.
supportsKittyAnim :: String -> Bool
supportsKittyAnim v = "kitty" `isPrefixOf` map toLower v

-- | Does this XTVERSION reply name a terminal that speaks kitty's file
-- transfer protocol (OSC 5113) as we speak it? kitty answers
-- @kitty(0.35.2)@. The protocol arrived in 0.24, but before 0.30.0 (when the
-- transfer kitten shipped) kitty's decoder rejected unpadded base64 and ran
-- names through @safe_string@, mangling @~@, spaces and non-ASCII, so every
-- transfer failed: 0.30.0 is the floor. Nothing else is trusted with it: a terminal
-- that does not know OSC 5113 would show nothing and never reply, and one
-- that merely claims kitty in another form is not kitty (plan 0051).
supportsFileTransfer :: String -> Bool
supportsFileTransfer v = case stripPrefixCI "kitty(" v of
  Just rest ->
    let (maj, r1) = span isDigit rest
        (mnr, _)  = span isDigit (drop 1 r1)
    in not (null maj) && take 1 r1 == "." && not (null mnr)
       && length maj <= 4 && length mnr <= 4
       && (read maj > (0 :: Int) || read mnr >= (30 :: Int))
  Nothing -> False
  where
    stripPrefixCI pre s
      | map toLower (take (length pre) s) == pre = Just (drop (length pre) s)
      | otherwise = Nothing

-- | Interpret a DECXCPR reply as the outcome of 'Cmedit.Ansi.repProbe': the
-- probe homes the cursor, prints two spaces and asks for two repeats, so on a
-- terminal with REP the cursor answers from column 5, and from column 3 on
-- one that ignored it. Any other position is somebody else's reply.
repProbeResult :: Int -> Int -> Maybe Bool
repProbeResult row col
  | row == 1 && col == 5 = Just True
  | row == 1 && col == 3 = Just False
  | otherwise            = Nothing
