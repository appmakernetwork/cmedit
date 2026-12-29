# cmedit shell integration for zsh. cmedit points ZDOTDIR at this directory
# so that zsh reads this file; it reads your own .zlogin with your ZDOTDIR back
# in place (CMEDIT_ORIG_ZDOTDIR holds it, unset when you have none).
if (( ${+CMEDIT_NONCE} )); then typeset -g __cmedit_nonce=$CMEDIT_NONCE; unset CMEDIT_NONCE; fi
if [[ -z ${__cmedit_zdot-} ]]; then typeset -g __cmedit_zdot=$ZDOTDIR; fi
if (( ${+CMEDIT_ORIG_ZDOTDIR} )); then ZDOTDIR=$CMEDIT_ORIG_ZDOTDIR; else unset ZDOTDIR; fi
if [[ ${ZDOTDIR-$HOME} != "$__cmedit_zdot" && -r ${ZDOTDIR-$HOME}/.zlogin ]]; then
  builtin source ${ZDOTDIR-$HOME}/.zlogin
fi
unset CMEDIT_ORIG_ZDOTDIR __cmedit_zdot
