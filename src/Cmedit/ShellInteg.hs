{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case -funfolding-use-threshold=20 #-}
-- | Shell integration for the terminal panel (plan 0046 §6): the startup
-- snippets that make bash, zsh and fish mark their prompts and commands, and
-- how to start each shell so that it reads them.
--
-- What the shell then sends, all terminated by BEL:
--
-- > OSC 133 ; A          a prompt starts
-- > OSC 133 ; B          the prompt ended, the user types
-- > OSC 633 ; E ; line ; nonce   the command line (\ as \\, ; as \x3b, controls as \xHH)
-- > OSC 133 ; C          the command runs
-- > OSC 133 ; D ; n      the command finished with status n
-- > OSC 7 ; file://host/path   the working directory, at each prompt
--
-- The nonce authenticates the command line (as VS Code's @VSCODE_NONCE@):
-- the driver gives each terminal 128 random bits in @CMEDIT_NONCE@; each
-- snippet copies it into an unexported shell variable and removes it from
-- the environment before anything else runs, so the programs the shell
-- starts never see it, and appends it to every 633;E it sends. A program's
-- output can send the same sequences (a @cat@ of a hostile file) but not
-- the nonce, so the editor never types back a line that lacks it.
--
-- Rules the snippets keep: the user's own startup files are read first and
-- as the shell would have read them; sourcing a snippet twice installs
-- nothing twice; a shell too old for it, or not interactive, is left alone;
-- the user's @PROMPT_COMMAND@, @precmd@ \/ @preexec@ hooks and
-- @fish_prompt@ keep working and see the status they expect; the marks
-- inside a prompt are wrapped so they do not count toward its width.
--
-- * __bash__ (4.4 or later; older ones get no marks): started with
--   @--rcfile dir\/bashrc@ and __without__ @-l@ (a login bash ignores
--   @--rcfile@). The file reads @~\/.bashrc@, or, when the environment has
--   @CMEDIT_SHELL_LOGIN=1@, what a login shell reads (@\/etc\/profile@, then
--   the first of @~\/.bash_profile@, @~\/.bash_login@, @~\/.profile@). D and
--   OSC 7 come from the front of @PROMPT_COMMAND@, A and B are put around
--   @PS1@ (inside @\\[ \\]@) from the end of it, E and C come from @PS0@. The
--   command line is read from the history; when the history did not take
--   the line (a repeat under @ignoredups@ cannot be told from a line hidden
--   by @ignorespace@) E is left out, and the report shows the foreground
--   process's command line instead.
-- * __zsh__: @ZDOTDIR@ is pointed at @dir\/zsh@, whose four startup files
--   each read the user's file of the same name with the user's @ZDOTDIR@
--   restored; after the last one @ZDOTDIR@ is the user's again. The hooks
--   go on @precmd_functions@ \/ @preexec_functions@.
-- * __fish__ (3.0 or later): @dir\/fish@ goes at the front of
--   @XDG_DATA_DIRS@, so @dir\/fish\/fish\/vendor_conf.d\/cmedit.fish@ loads;
--   it takes the directory out of @XDG_DATA_DIRS@ again.
--
-- Pure: the driver writes 'igFiles' (mode 0600, in a 0700 directory) and
-- spawns the shell with 'igArgs' and 'igEnv'.
module Cmedit.ShellInteg
  ( Integration(..)
  , shellIntegration
    -- * Beyond the contract
  , ShellKind(..)
  , shellKind
  ) where

import Data.Text (Text)
import qualified Data.Text as T
import System.FilePath (takeFileName, (</>))

data Integration = Integration
  { igFiles :: ![(FilePath, Text)]    -- ^ Relative to the private directory; written 0600.
  , igEnv   :: ![(String, String)]    -- ^ Added to, or overriding, the environment.
  , igArgs  :: ![String]              -- ^ Extra shell arguments (before any others).
  } deriving (Eq, Show)

data ShellKind = Bash | Zsh | Fish
  deriving (Eq, Show)

-- | The shell a path names, by its file name; a login shell's leading @-@ is
-- ignored.
shellKind :: FilePath -> Maybe ShellKind
shellKind path = case dropWhile (== '-') (takeFileName path) of
  "bash" -> Just Bash
  "zsh"  -> Just Zsh
  "fish" -> Just Fish
  _      -> Nothing

-- | Shell path, the private directory (absolute), the current environment.
-- 'Nothing' for a shell other than bash, zsh and fish. Every integration
-- also sets @CMEDIT_TERM=1@.
shellIntegration :: FilePath -> FilePath -> [(String, String)] -> Maybe Integration
shellIntegration shell dir env = build <$> shellKind shell
  where
    base = [("CMEDIT_TERM", "1")]
    build Bash = Integration
      { igFiles = [("bashrc", T.unlines bashLines)]
      , igEnv   = base
      , igArgs  = ["--rcfile", dir </> "bashrc"] }
    build Zsh = Integration
      { igFiles = [ ("zsh/.zshenv",   zshFile ".zshenv" zshKeep)
                  , ("zsh/.zprofile", zshFile ".zprofile" zshKeep)
                  , ("zsh/.zshrc",    zshFile ".zshrc" zshHooks)
                  , ("zsh/.zlogin",   zshFile ".zlogin" zshLast) ]
      , igEnv   = base ++ [("ZDOTDIR", dir </> "zsh")]
                    ++ [ ("CMEDIT_ORIG_ZDOTDIR", z) | Just z <- [lookup "ZDOTDIR" env] ]
      , igArgs  = [] }
    build Fish =
      let ours = dir </> "fish"
      in Integration
           { igFiles = [("fish/fish/vendor_conf.d/cmedit.fish", T.unlines fishLines)]
           , igEnv   = base ++ [("CMEDIT_FISH_XDG", ours)] ++ case lookup "XDG_DATA_DIRS" env of
                         Just ds | not (null ds) -> [("XDG_DATA_DIRS", ours ++ ":" ++ ds)]
                         -- the default the XDG specification gives an unset variable
                         _ -> [ ("XDG_DATA_DIRS", ours ++ ":/usr/local/share:/usr/share")
                              , ("CMEDIT_FISH_XDG_UNSET", "1") ]
           , igArgs  = [] }

zshFile :: Text -> [Text] -> Text
zshFile name rest = T.unlines (map (T.replace "@F@" name) (zshHead ++ rest))

-- | The bash startup file (@bashrc@, given to @--rcfile@).
bashLines :: [Text]
bashLines =
  [ "# cmedit shell integration for bash. cmedit starts bash with --rcfile on"
  , "# this file, which reads your own startup files first and then adds the"
  , "# marks the terminal panel uses (OSC 133, OSC 633;E, OSC 7)."
  , "# The nonce that authenticates the command lines: kept, unexported, and"
  , "# taken out of the environment before anything else runs."
  , "if [ -n \"${CMEDIT_NONCE:-}\" ]; then"
  , "  __cmedit_nonce=$CMEDIT_NONCE"
  , "  unset CMEDIT_NONCE"
  , "fi"
  , "if [ -n \"${CMEDIT_SHELL_LOGIN:-}\" ]; then"
  , "  unset CMEDIT_SHELL_LOGIN"
  , "  if [ -r /etc/profile ]; then . /etc/profile; fi"
  , "  if [ -r ~/.bash_profile ]; then . ~/.bash_profile"
  , "  elif [ -r ~/.bash_login ]; then . ~/.bash_login"
  , "  elif [ -r ~/.profile ]; then . ~/.profile"
  , "  fi"
  , "elif [ -r ~/.bashrc ]; then"
  , "  . ~/.bashrc"
  , "fi"
  , ""
  , "if [[ $- == *i* && -n ${BASH_VERSINFO:-} ]] &&"
  , "   (( BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4) )); then"
  , "  if [[ -z ${__cmedit_integ:-} ]]; then"
  , "    __cmedit_integ=1"
  , "    __cmedit_ran="
  , "    __cmedit_hist="
  , "    __cmedit_ps1="
  , "    __cmedit_out="
  , "  fi"
  , ""
  , "  # The command line for OSC 633;E, escaped as VS Code does."
  , "  __cmedit_esc() {"
  , "    local s=${1:0:2000} o= c i"
  , "    s=${s//\\\\/\\\\\\\\}"
  , "    s=${s//;/\\\\x3b}"
  , "    if [[ $s == *[[:cntrl:]]* ]]; then"
  , "      for (( i = 0; i < ${#s}; i++ )); do"
  , "        c=${s:i:1}"
  , "        if [[ $c == [[:cntrl:]] ]]; then printf -v c '\\\\x%02x' \"'$c\"; fi"
  , "        o+=$c"
  , "      done"
  , "      s=$o"
  , "    fi"
  , "    __cmedit_out=$s"
  , "  }"
  , ""
  , "  # OSC 7: the working directory as a file URL."
  , "  __cmedit_cwd() {"
  , "    local p=$PWD o= c i"
  , "    if [[ $p == *[!A-Za-z0-9/._~-]* ]]; then"
  , "      local LC_ALL=C"
  , "      for (( i = 0; i < ${#p}; i++ )); do"
  , "        c=${p:i:1}"
  , "        case $c in"
  , "          [A-Za-z0-9/._~-]) o+=$c ;;"
  , "          *) printf -v c '%%%02X' \"'$c\"; o+=${c: -3} ;;"
  , "        esac"
  , "      done"
  , "      p=$o"
  , "    fi"
  , "    printf '\\e]7;file://%s%s\\a' \"${HOSTNAME:-}\" \"$p\""
  , "  }"
  , ""
  , "  # First in PROMPT_COMMAND: the finished command's status, then the cwd."
  , "  __cmedit_precmd() {"
  , "    local st=$?"
  , "    if [[ -n $__cmedit_ran ]]; then"
  , "      __cmedit_ran="
  , "      printf '\\e]133;D;%s\\a' \"$st\""
  , "    fi"
  , "    __cmedit_hist=$HISTCMD"
  , "    __cmedit_cwd"
  , "    return \"$st\""
  , "  }"
  , ""
  , "  # Last in PROMPT_COMMAND: wrap whatever PS1 is now in the prompt marks."
  , "  __cmedit_prompt() {"
  , "    local st=$?"
  , "    if [[ $PS1 != \"$__cmedit_ps1\" ]]; then"
  , "      PS1=${PS1//'\\[\\e]133;A\\a\\]'/}"
  , "      PS1=${PS1//'\\[\\e]133;B\\a\\]'/}"
  , "      PS1='\\[\\e]133;A\\a\\]'$PS1'\\[\\e]133;B\\a\\]'"
  , "      __cmedit_ps1=$PS1"
  , "    fi"
  , "    return \"$st\""
  , "  }"
  , ""
  , "  # Run from PS0 (in a subshell): the command line when the history has it,"
  , "  # then the mark. A line the history did not take (a leading space with"
  , "  # ignorespace, HISTIGNORE) is not reported, so that the previous command"
  , "  # is never shown in its place."
  , "  __cmedit_preexec() {"
  , "    local h n"
  , "    h=$(HISTTIMEFORMAT='' builtin history 1 2>/dev/null)"
  , "    h=${h#\"${h%%[![:space:]]*}\"}"
  , "    n=${h%%[!0-9]*}"
  , "    h=${h#\"$n\"}"
  , "    h=${h#?}"
  , "    h=${h# }"
  , "    if [[ -n $n && -n $h ]] &&"
  , "       [[ $HISTCMD != \"$__cmedit_hist\" ||"
  , "          ( -z ${HISTIGNORE:-} && ${HISTCONTROL:-} != *ignorespace* && ${HISTCONTROL:-} != *ignoreboth* ) ]]; then"
  , "      __cmedit_esc \"$h\""
  , "      printf '\\e]633;E;%s;%s\\a' \"$__cmedit_out\" \"${__cmedit_nonce:-}\""
  , "    fi"
  , "    printf '\\e]133;C\\a'"
  , "  }"
  , ""
  , "  # Sourced again, this installs nothing twice; it puts the hooks back if"
  , "  # your startup files replaced PROMPT_COMMAND or PS0."
  , "  case \"$(declare -p PROMPT_COMMAND 2>/dev/null)\" in"
  , "    *__cmedit_precmd*) ;;"
  , "    'declare -a'*)"
  , "      PROMPT_COMMAND=(__cmedit_precmd \"${PROMPT_COMMAND[@]}\" __cmedit_prompt) ;;"
  , "    *)"
  , "      PROMPT_COMMAND=\"__cmedit_precmd\"${PROMPT_COMMAND:+$'\\n'\"$PROMPT_COMMAND\"}$'\\n'\"__cmedit_prompt\" ;;"
  , "  esac"
  , "  case ${PS0:-} in"
  , "    *__cmedit_preexec*) ;;"
  , "    *) PS0='${__cmedit_arr[__cmedit_ran=1]:+}$(__cmedit_preexec)'${PS0:-} ;;"
  , "  esac"
  , "fi"
  ]

-- | Start of each zsh startup file; @\@F\@@ is the file name.
zshHead :: [Text]
zshHead =
  [ "# cmedit shell integration for zsh. cmedit points ZDOTDIR at this directory"
  , "# so that zsh reads this file; it reads your own @F@ with your ZDOTDIR back"
  , "# in place (CMEDIT_ORIG_ZDOTDIR holds it, unset when you have none)."
  , "if (( ${+CMEDIT_NONCE} )); then typeset -g __cmedit_nonce=$CMEDIT_NONCE; unset CMEDIT_NONCE; fi"
  , "if [[ -z ${__cmedit_zdot-} ]]; then typeset -g __cmedit_zdot=$ZDOTDIR; fi"
  , "if (( ${+CMEDIT_ORIG_ZDOTDIR} )); then ZDOTDIR=$CMEDIT_ORIG_ZDOTDIR; else unset ZDOTDIR; fi"
  , "if [[ ${ZDOTDIR-$HOME} != \"$__cmedit_zdot\" && -r ${ZDOTDIR-$HOME}/@F@ ]]; then"
  , "  builtin source ${ZDOTDIR-$HOME}/@F@"
  , "fi"
  ]

-- | End of @.zshenv@ and @.zprofile@.
zshKeep :: [Text]
zshKeep =
  [ "# Your @F@ may have moved ZDOTDIR: remember where, then point zsh back here"
  , "# for the next startup file."
  , "if (( ${+ZDOTDIR} )); then export CMEDIT_ORIG_ZDOTDIR=$ZDOTDIR; else unset CMEDIT_ORIG_ZDOTDIR; fi"
  , "if [[ -o interactive ]]; then ZDOTDIR=$__cmedit_zdot; fi"
  ]

-- | End of @.zshrc@: the hooks.
zshHooks :: [Text]
zshHooks =
  [ ""
  , "if [[ -o interactive && -z ${__cmedit_integ-} ]]; then"
  , "  typeset -g __cmedit_integ=1 __cmedit_ran= __cmedit_out="
  , ""
  , "  # The command line for OSC 633;E, escaped as VS Code does."
  , "  __cmedit_esc() {"
  , "    builtin emulate -L zsh"
  , "    local s=${1[1,2000]} o= c i"
  , "    s=${s//\\\\/\\\\\\\\}"
  , "    s=${s//;/\\\\x3b}"
  , "    if [[ $s == *[[:cntrl:]]* ]]; then"
  , "      for (( i = 1; i <= $#s; i++ )); do"
  , "        c=$s[i]"
  , "        if [[ $c == [[:cntrl:]] ]]; then"
  , "          c=${(l:2::0:)$(( [##16] #c ))}"
  , "          c=\"\\\\x${(L)c}\""
  , "        fi"
  , "        o+=$c"
  , "      done"
  , "      s=$o"
  , "    fi"
  , "    __cmedit_out=$s"
  , "  }"
  , ""
  , "  # OSC 7: the working directory as a file URL."
  , "  __cmedit_cwd() {"
  , "    builtin emulate -L zsh"
  , "    builtin setopt extendedglob"
  , "    local LC_ALL=C"
  , "    builtin printf '\\e]7;file://%s%s\\a' \"$HOST\" \"${PWD//(#m)([^@-Za-z&-;_~])/%${(l:2::0:)$(([##16]#MATCH))}}\""
  , "  }"
  , ""
  , "  # First precmd hook: the finished command's status, then the cwd."
  , "  __cmedit_precmd() {"
  , "    local st=$?"
  , "    if [[ -n $__cmedit_ran ]]; then"
  , "      __cmedit_ran="
  , "      builtin print -n \"\\e]133;D;${st}\\a\""
  , "    fi"
  , "    __cmedit_cwd"
  , "    return $st"
  , "  }"
  , ""
  , "  # Last precmd hook: wrap whatever PS1 is now in the prompt marks."
  , "  __cmedit_prompt() {"
  , "    local st=$?"
  , "    if [[ $PS1 != *$'\\e]133;A\\a'* ]]; then"
  , "      PS1=$'%{\\e]133;A\\a%}'\"$PS1\"$'%{\\e]133;B\\a%}'"
  , "    fi"
  , "    return $st"
  , "  }"
  , ""
  , "  __cmedit_preexec() {"
  , "    __cmedit_ran=1"
  , "    __cmedit_esc \"$1\""
  , "    builtin print -rn -- $'\\e]633;E;'\"$__cmedit_out;${__cmedit_nonce-}\"$'\\a\\e]133;C\\a'"
  , "  }"
  , ""
  , "  typeset -ga precmd_functions preexec_functions"
  , "  precmd_functions=(__cmedit_precmd ${precmd_functions:#__cmedit_(precmd|prompt)} __cmedit_prompt)"
  , "  preexec_functions=(${preexec_functions:#__cmedit_preexec} __cmedit_preexec)"
  , "fi"
  , ""
  , "# A login shell still has .zlogin to read from here; otherwise this is the"
  , "# last file and ZDOTDIR stays as you have it."
  , "if [[ -o login ]]; then"
  , "  if (( ${+ZDOTDIR} )); then export CMEDIT_ORIG_ZDOTDIR=$ZDOTDIR; else unset CMEDIT_ORIG_ZDOTDIR; fi"
  , "  ZDOTDIR=$__cmedit_zdot"
  , "else"
  , "  unset CMEDIT_ORIG_ZDOTDIR __cmedit_zdot"
  , "fi"
  ]

-- | End of @.zlogin@.
zshLast :: [Text]
zshLast =
  [ "unset CMEDIT_ORIG_ZDOTDIR __cmedit_zdot"
  ]

-- | The fish snippet (@vendor_conf.d\/cmedit.fish@).
fishLines :: [Text]
fishLines =
  [ "# cmedit shell integration for fish. cmedit puts this directory at the front"
  , "# of XDG_DATA_DIRS so that fish reads this file before your config.fish."
  , ""
  , "# The nonce that authenticates the command lines: kept, unexported, and"
  , "# taken out of the environment for the programs you run."
  , "if set -q CMEDIT_NONCE"
  , "    set -g __cmedit_nonce $CMEDIT_NONCE"
  , "    set -e CMEDIT_NONCE"
  , "end"
  , ""
  , "# Take the directory out of XDG_DATA_DIRS again, for the programs you run."
  , "if set -q CMEDIT_FISH_XDG"
  , "    if set -q CMEDIT_FISH_XDG_UNSET"
  , "        set -e XDG_DATA_DIRS"
  , "        set -e CMEDIT_FISH_XDG_UNSET"
  , "    else"
  , "        set -gx XDG_DATA_DIRS (string join : -- (string match -v -- \"$CMEDIT_FISH_XDG\" (string split : -- \"$XDG_DATA_DIRS\")))"
  , "    end"
  , "    set -e CMEDIT_FISH_XDG"
  , "end"
  , ""
  , "if status --is-interactive; and not set -q __cmedit_integ; and string match -qr '^([3-9]|[1-9][0-9])\\.' -- \"$version\""
  , "    set -g __cmedit_integ 1"
  , ""
  , "    # The command line for OSC 633;E, escaped as VS Code does."
  , "    function __cmedit_esc"
  , "        test -n \"$argv[1]\"; or return 0"
  , "        set -l s (string sub -l 2000 -- \"$argv[1]\" | string replace -a '\\\\' '\\\\\\\\' | string join '\\x0a')"
  , "        set s (string replace -a ';' '\\x3b' -- \"$s\")"
  , "        set s (string replace -a \\e '\\x1b' -- \"$s\")"
  , "        set s (string replace -a \\a '\\x07' -- \"$s\")"
  , "        set s (string replace -a \\t '\\x09' -- \"$s\")"
  , "        set s (string replace -a \\r '\\x0d' -- \"$s\")"
  , "        string replace -ra '[[:cntrl:]]' '' -- \"$s\""
  , "    end"
  , ""
  , "    function __cmedit_preexec --on-event fish_preexec"
  , "        set -l c (__cmedit_esc $argv[1])"
  , "        printf '\\e]633;E;%s;%s\\a\\e]133;C\\a' \"$c\" \"$__cmedit_nonce\""
  , "    end"
  , ""
  , "    function __cmedit_postexec --on-event fish_postexec"
  , "        printf '\\e]133;D;%s\\a' $status"
  , "    end"
  , ""
  , "    function __cmedit_prompt --on-event fish_prompt"
  , "        printf '\\e]133;A\\a\\e]7;file://%s%s\\a' \"$hostname\" (string escape --style=url -- \"$PWD\")"
  , "        # Your fish_prompt exists by now: end it with the prompt-end mark."
  , "        if not functions -q __cmedit_user_prompt; and functions -q fish_prompt"
  , "            functions -c fish_prompt __cmedit_user_prompt"
  , "            function fish_prompt"
  , "                __cmedit_user_prompt $argv"
  , "                printf '\\e]133;B\\a'"
  , "            end"
  , "        end"
  , "    end"
  , "end"
  ]
