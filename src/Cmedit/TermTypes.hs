{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | Shared data types for the integrated terminal panel (plan 0046).
--
-- A leaf: imports nothing from the editor. The emulator ("Cmedit.VtScreen"),
-- the key encoder ("Cmedit.VtKeys"), the process sampler
-- ("Cmedit.ProcStat"), the command statistics ("Cmedit.TermStats") and the
-- hub all speak these types, so none of them needs to import another.
-- The contract is @docs/plans/completed/0046-contracts.md@.
module Cmedit.TermTypes
  ( -- * Modes the child program sets
    VtModes(..)
  , defaultVtModes
  , kittyFlagsHonoured
  , MouseTrack(..)
  , MouseEnc(..)
  , CursorShape(..)
    -- * What the editor knows about the real terminal
  , VtHost(..)
  , defaultVtHost
    -- * Events the emulator reports
  , VtEvent(..)
  , ShellMark(..)
    -- * Signals to the foreground job
  , PtySignal(..)
    -- * Process samples
  , ProcSample(..)
  , ProcSnapshot(..)
    -- * The private directory's checks
  , PathStat(..)
  ) where

import qualified Data.ByteString as BS
import Data.Text (Text)

-- | Which mouse events the child asked for (DECSET 9 / 1000 / 1002 / 1003).
data MouseTrack
  = MouseOff
  | MouseX10       -- ^ 9: presses only.
  | MouseNormal    -- ^ 1000: presses and releases.
  | MouseButtonEvt -- ^ 1002: and motion while a button is down.
  | MouseAnyEvt    -- ^ 1003: and all motion.
  deriving (Eq, Show)

-- | How mouse reports are encoded (DECSET 1005 / 1006 / 1015 / 1016).
data MouseEnc = EncDefault | EncUtf8 | EncSgr | EncUrxvt | EncSgrPixels
  deriving (Eq, Show)

data CursorShape = CursorBlock | CursorUnderline | CursorBar
  deriving (Eq, Show)

-- | The input-side modes the child program has set. The key, mouse, paste
-- and focus encoders read only this.
data VtModes = VtModes
  { vmAppCursor      :: !Bool        -- ^ DECCKM (?1): arrows send @ESC O A@.
  , vmAppKeypad      :: !Bool        -- ^ DECKPAM (@ESC =@).
  , vmBracketedPaste :: !Bool        -- ^ ?2004.
  , vmMouse          :: !MouseTrack
  , vmMouseEnc       :: !MouseEnc
  , vmFocusEvents    :: !Bool        -- ^ ?1004.
  , vmKittyFlags     :: !Int         -- ^ Kitty keyboard flags in force (@CSI > f u@ stack top); 0 = legacy.
  , vmAltScreen      :: !Bool        -- ^ ?1049 / ?1047 / ?47 active.
  , vmCursorVisible  :: !Bool        -- ^ DECTCEM (?25).
  , vmNewline        :: !Bool        -- ^ LNM (mode 20): Enter sends CR LF.
  } deriving (Eq, Show)

defaultVtModes :: VtModes
defaultVtModes = VtModes
  { vmAppCursor = False, vmAppKeypad = False, vmBracketedPaste = False
  , vmMouse = MouseOff, vmMouseEnc = EncDefault, vmFocusEvents = False
  , vmKittyFlags = 0, vmAltScreen = False, vmCursorVisible = True
  , vmNewline = False }

-- | What the editor knows about the real terminal, pushed into every
-- emulator ('Cmedit.VtScreen.vtSetHost'): the cell size in pixels (so
-- @CSI 14 t@ / @CSI 16 t@ and SGR-Pixels mouse reports can be answered) and
-- whether the real terminal draws pixels (kitty graphics or sixel), in which
-- case the panel offers both protocols to its programs and shows their
-- pictures through whichever the real terminal has.
data VtHost = VtHost
  { vhCellPx    :: !(Maybe (Int, Int))   -- ^ (width, height) of a cell in pixels, when the real terminal said.
  , vhGraphics  :: !Bool                 -- ^ The real terminal draws pixels.
  } deriving (Eq, Show)

defaultVtHost :: VtHost
defaultVtHost = VtHost Nothing False

-- | The kitty keyboard flags the key encoder ("Cmedit.VtKeys") honours:
-- 1 (disambiguate), 4 (alternate keys), 8 (all keys as escape codes) and 16
-- (associated text). Flag 2 (event types) is masked out wherever the child
-- sets flags, so a @CSI ? u@ query never claims it: the editor sees only key
-- presses (it asks the outer terminal for flag 1 alone), so it could never
-- send the repeat and release events a program enabling flag 2 waits for.
kittyFlagsHonoured :: Int
kittyFlagsHonoured = 29

-- | Shell-integration marks (OSC 133; OSC 633 is VS Code's dialect and maps
-- to the same marks).
data ShellMark
  = MarkPrompt                -- ^ 133;A: a prompt starts.
  | MarkInput !Int            -- ^ 133;B: the prompt ended, the user types the command from this column (of the mark's line).
  | MarkExec !(Maybe Text) !Bool
    -- ^ 133;C (or 633;E then C): the command runs; its command line when
    -- known, and whether that line is authenticated: its 633;E carried the
    -- terminal's nonce ('Cmedit.VtScreen.vtSetNonce'), so the shell
    -- integration sent it and not a program's output. An unauthenticated line
    -- is shown but never typed back into a shell.
  | MarkDone !(Maybe Int)     -- ^ 133;D[;status]: the command finished.
  deriving (Eq, Show)

-- | Something the emulator saw that the editor may act on. 'feed' returns
-- these in stream order. Nothing here is forwarded to the real terminal by
-- default (plan 0046 §9).
data VtEvent
  = VtReply !BS.ByteString    -- ^ Bytes to write back to the child (DA1, DSR, DECRQM, OSC 10/11, XTVERSION ...).
  | VtBell
  | VtTitle !Text             -- ^ OSC 0 / 2 (bounded).
  | VtCwd !String !FilePath   -- ^ OSC 7 @file:\/\/host\/path@: the host (as given, maybe empty) and the path, percent-decoded.
  | VtMark !Int !ShellMark    -- ^ A shell mark at this absolute line (see 'Cmedit.VtScreen.vtFirstAbs').
  | VtNotify !Text !Text      -- ^ OSC 9 body, or OSC 777;notify;title;body: (title, body).
  | VtClipboard !Text         -- ^ OSC 52 write, decoded. Dropped unless the user opted in.
  deriving (Eq, Show)

-- | A signal sent to the terminal's foreground job.
data PtySignal = PSInt | PSQuit | PSTerm | PSKill | PSStop | PSCont | PSHup
  deriving (Eq, Show, Enum, Bounded)

-- | One process, read from @\/proc@ (Linux) at one instant.
data ProcSample = ProcSample
  { psPid        :: !Int
  , psPpid       :: !Int
  , psPgid       :: !Int
  , psComm       :: !Text   -- ^ @\/proc\/pid\/stat@ comm (at most 15 bytes).
  , psCmdline    :: !Text   -- ^ argv joined with spaces, cut to 512 characters; the comm in brackets when unreadable.
  , psState      :: !Char   -- ^ R, S, D, Z, T ...
  , psCpuTicks   :: !Int    -- ^ utime + stime, in clock ticks.
  , psStartTicks :: !Int    -- ^ Start time since boot, in clock ticks.
  , psRss        :: !Int    -- ^ Resident bytes (VmRSS).
  , psHwm        :: !Int    -- ^ Peak resident bytes (VmHWM); 0 when unreadable.
  , psThreads    :: !Int
  , psReadBytes  :: !Int    -- ^ @\/proc\/pid\/io@ read_bytes; -1 when unreadable.
  , psWriteBytes :: !Int    -- ^ @\/proc\/pid\/io@ write_bytes; -1 when unreadable.
  } deriving (Eq, Show)

-- | One sample of a terminal's process tree.
data ProcSnapshot = ProcSnapshot
  { snTime      :: !Double        -- ^ Monotonic seconds ('GHC.Clock.getMonotonicTime').
  , snWall      :: !Double        -- ^ Wall-clock POSIX seconds, for display.
  , snTicks     :: !Int           -- ^ Clock ticks per second.
  , snShellPid  :: !Int
  , snFgPgid    :: !(Maybe Int)   -- ^ The pty's foreground process group ('tcgetpgrp').
  , snProcs     :: ![ProcSample]  -- ^ The shell and all its descendants.
  , snMemTotal  :: !Int           -- ^ Bytes of RAM (MemTotal); 0 when unknown.
  , snCpus      :: !Int           -- ^ Online CPUs; at least 1.
  } deriving (Eq, Show)

-- | What @lstat@ says about a path, for the checks on the terminal panel's
-- private directory ("Cmedit.TermDrv.privateDir"): never follows a symlink.
data PathStat = PathStat
  { pstDir   :: !Bool   -- ^ A directory (and not a symlink to one).
  , pstLink  :: !Bool   -- ^ A symbolic link.
  , pstOwner :: !Int    -- ^ Owner uid.
  , pstMode  :: !Int    -- ^ Permission bits (@st_mode & 07777@).
  } deriving (Eq, Show)
