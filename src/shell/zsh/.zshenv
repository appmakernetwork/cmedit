# cmedit shell integration for zsh. cmedit points ZDOTDIR at this directory
# so that zsh reads this file; it reads your own .zshenv with your ZDOTDIR back
# in place (CMEDIT_ORIG_ZDOTDIR holds it, unset when you have none).
if (( ${+CMEDIT_NONCE} )); then typeset -g __cmedit_nonce=$CMEDIT_NONCE; unset CMEDIT_NONCE; fi
if [[ -z ${__cmedit_zdot-} ]]; then typeset -g __cmedit_zdot=$ZDOTDIR; fi
if (( ${+CMEDIT_ORIG_ZDOTDIR} )); then ZDOTDIR=$CMEDIT_ORIG_ZDOTDIR; else unset ZDOTDIR; fi
if [[ ${ZDOTDIR-$HOME} != "$__cmedit_zdot" && -r ${ZDOTDIR-$HOME}/.zshenv ]]; then
  builtin source ${ZDOTDIR-$HOME}/.zshenv
fi
# Your .zshenv may have moved ZDOTDIR: remember where, then point zsh back here
# for the next startup file.
if (( ${+ZDOTDIR} )); then export CMEDIT_ORIG_ZDOTDIR=$ZDOTDIR; else unset CMEDIT_ORIG_ZDOTDIR; fi
if [[ -o interactive ]]; then ZDOTDIR=$__cmedit_zdot; fi
