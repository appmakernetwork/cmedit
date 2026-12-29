# cmedit shell integration for zsh. cmedit points ZDOTDIR at this directory
# so that zsh reads this file; it reads your own .zshrc with your ZDOTDIR back
# in place (CMEDIT_ORIG_ZDOTDIR holds it, unset when you have none).
if (( ${+CMEDIT_NONCE} )); then typeset -g __cmedit_nonce=$CMEDIT_NONCE; unset CMEDIT_NONCE; fi
if [[ -z ${__cmedit_zdot-} ]]; then typeset -g __cmedit_zdot=$ZDOTDIR; fi
if (( ${+CMEDIT_ORIG_ZDOTDIR} )); then ZDOTDIR=$CMEDIT_ORIG_ZDOTDIR; else unset ZDOTDIR; fi
if [[ ${ZDOTDIR-$HOME} != "$__cmedit_zdot" && -r ${ZDOTDIR-$HOME}/.zshrc ]]; then
  builtin source ${ZDOTDIR-$HOME}/.zshrc
fi

if [[ -o interactive && -z ${__cmedit_integ-} ]]; then
  typeset -g __cmedit_integ=1 __cmedit_ran= __cmedit_out=

  # The command line for OSC 633;E, escaped as VS Code does.
  __cmedit_esc() {
    builtin emulate -L zsh
    local s=${1[1,2000]} o= c i
    s=${s//\\/\\\\}
    s=${s//;/\\x3b}
    if [[ $s == *[[:cntrl:]]* ]]; then
      for (( i = 1; i <= $#s; i++ )); do
        c=$s[i]
        if [[ $c == [[:cntrl:]] ]]; then
          c=${(l:2::0:)$(( [##16] #c ))}
          c="\\x${(L)c}"
        fi
        o+=$c
      done
      s=$o
    fi
    __cmedit_out=$s
  }

  # OSC 7: the working directory as a file URL.
  __cmedit_cwd() {
    builtin emulate -L zsh
    builtin setopt extendedglob
    local LC_ALL=C
    builtin printf '\e]7;file://%s%s\a' "$HOST" "${PWD//(#m)([^@-Za-z&-;_~])/%${(l:2::0:)$(([##16]#MATCH))}}"
  }

  # First precmd hook: the finished command's status, then the cwd.
  __cmedit_precmd() {
    local st=$?
    if [[ -n $__cmedit_ran ]]; then
      __cmedit_ran=
      builtin print -n "\e]133;D;${st}\a"
    fi
    __cmedit_cwd
    return $st
  }

  # Last precmd hook: wrap whatever PS1 is now in the prompt marks.
  __cmedit_prompt() {
    local st=$?
    if [[ $PS1 != *$'\e]133;A\a'* ]]; then
      PS1=$'%{\e]133;A\a%}'"$PS1"$'%{\e]133;B\a%}'
    fi
    return $st
  }

  __cmedit_preexec() {
    __cmedit_ran=1
    __cmedit_esc "$1"
    builtin print -rn -- $'\e]633;E;'"$__cmedit_out;${__cmedit_nonce-}"$'\a\e]133;C\a'
  }

  typeset -ga precmd_functions preexec_functions
  precmd_functions=(__cmedit_precmd ${precmd_functions:#__cmedit_(precmd|prompt)} __cmedit_prompt)
  preexec_functions=(${preexec_functions:#__cmedit_preexec} __cmedit_preexec)
fi

# A login shell still has .zlogin to read from here; otherwise this is the
# last file and ZDOTDIR stays as you have it.
if [[ -o login ]]; then
  if (( ${+ZDOTDIR} )); then export CMEDIT_ORIG_ZDOTDIR=$ZDOTDIR; else unset CMEDIT_ORIG_ZDOTDIR; fi
  ZDOTDIR=$__cmedit_zdot
else
  unset CMEDIT_ORIG_ZDOTDIR __cmedit_zdot
fi
