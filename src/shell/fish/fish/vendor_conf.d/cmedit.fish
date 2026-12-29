# cmedit shell integration for fish. cmedit puts this directory at the front
# of XDG_DATA_DIRS so that fish reads this file before your config.fish.

# The nonce that authenticates the command lines: kept, unexported, and
# taken out of the environment for the programs you run.
if set -q CMEDIT_NONCE
    set -g __cmedit_nonce $CMEDIT_NONCE
    set -e CMEDIT_NONCE
end

# Take the directory out of XDG_DATA_DIRS again, for the programs you run.
if set -q CMEDIT_FISH_XDG
    if set -q CMEDIT_FISH_XDG_UNSET
        set -e XDG_DATA_DIRS
        set -e CMEDIT_FISH_XDG_UNSET
    else
        set -gx XDG_DATA_DIRS (string join : -- (string match -v -- "$CMEDIT_FISH_XDG" (string split : -- "$XDG_DATA_DIRS")))
    end
    set -e CMEDIT_FISH_XDG
end

if status --is-interactive; and not set -q __cmedit_integ; and string match -qr '^([3-9]|[1-9][0-9])\.' -- "$version"
    set -g __cmedit_integ 1

    # The command line for OSC 633;E, escaped as VS Code does.
    function __cmedit_esc
        test -n "$argv[1]"; or return 0
        set -l s (string sub -l 2000 -- "$argv[1]" | string replace -a '\\' '\\\\' | string join '\x0a')
        set s (string replace -a ';' '\x3b' -- "$s")
        set s (string replace -a \e '\x1b' -- "$s")
        set s (string replace -a \a '\x07' -- "$s")
        set s (string replace -a \t '\x09' -- "$s")
        set s (string replace -a \r '\x0d' -- "$s")
        string replace -ra '[[:cntrl:]]' '' -- "$s"
    end

    function __cmedit_preexec --on-event fish_preexec
        set -l c (__cmedit_esc $argv[1])
        printf '\e]633;E;%s;%s\a\e]133;C\a' "$c" "$__cmedit_nonce"
    end

    function __cmedit_postexec --on-event fish_postexec
        printf '\e]133;D;%s\a' $status
    end

    function __cmedit_prompt --on-event fish_prompt
        printf '\e]133;A\a\e]7;file://%s%s\a' "$hostname" (string escape --style=url -- "$PWD")
        # Your fish_prompt exists by now: end it with the prompt-end mark.
        if not functions -q __cmedit_user_prompt; and functions -q fish_prompt
            functions -c fish_prompt __cmedit_user_prompt
            function fish_prompt
                __cmedit_user_prompt $argv
                printf '\e]133;B\a'
            end
        end
    end
end
