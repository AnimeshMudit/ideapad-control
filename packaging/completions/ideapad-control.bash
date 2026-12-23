# bash completion for ideapad-control

_ideapad_control_values() {
    case $1 in
        profile) echo "power-saver balanced performance" ;;
        conservation | cpu-boost | fn-lock | usb-charging) echo "on off" ;;
        charge-type) echo "fast standard long-life" ;;
        kbd-backlight) echo "off low high" ;;
    esac
}

# Names from the tool itself (they can contain spaces), inserted quoted.
_ideapad_control_names() {
    local IFS=$'\n'
    COMPREPLY=($(compgen -W "$(ideapad-control __complete "$1" 2>/dev/null)" -- "$cur"))
    compopt -o filenames 2>/dev/null
}

_ideapad_control() {
    local cur=${COMP_WORDS[COMP_CWORD]} prev=${COMP_WORDS[COMP_CWORD-1]}
    local cmds="status report doctor controls set toggle cycle keybinds auto saver notify bench preset insights history"
    local opts="--json --csv --window --load --core --seconds --dry-run --force --details --name --direct --bus --root --help"
    local controls="conservation profile charge-type cpu-boost kbd-backlight fn-lock usb-charging"
    local i cmd="" cmd_at=0

    case $prev in
        --bus) COMPREPLY=($(compgen -W "system session" -- "$cur")); return ;;
        --root) COMPREPLY=($(compgen -d -- "$cur")); return ;;
        --load) COMPREPLY=($(compgen -W "one all fast compact" -- "$cur")); return ;;
        --window | --name | --core | --seconds) return ;;
    esac

    for ((i = 1; i < COMP_CWORD; i++)); do
        case ${COMP_WORDS[i]} in
            --bus | --root | --window | --name | --load | --core | --seconds) ((i++)) ;;
            -*) ;;
            *) cmd=${COMP_WORDS[i]}; cmd_at=$i; break ;;
        esac
    done

    if [[ -z $cmd ]]; then
        COMPREPLY=($(compgen -W "$cmds" -- "$cur"))
        [[ $cur == -* ]] && COMPREPLY=($(compgen -W "$opts" -- "$cur"))
        return
    fi
    if [[ $cur == -* ]]; then
        COMPREPLY=($(compgen -W "$opts" -- "$cur"))
        return
    fi

    # The words after the command that are neither flags nor flag values.
    local args=() j
    for ((j = cmd_at + 1; j < COMP_CWORD; j++)); do
        case ${COMP_WORDS[j]} in
            --bus | --root | --window | --name | --load | --core | --seconds) ((j++)) ;;
            -*) ;;
            *) args+=("${COMP_WORDS[j]}") ;;
        esac
    done
    local n=${#args[@]} words=""

    case $cmd in
        set)
            if ((n == 0)); then words=$controls; elif ((n == 1)); then words=$(_ideapad_control_values "${args[0]}"); fi ;;
        toggle)
            ((n == 0)) && words="auto cpu-boost fn-lock usb-charging conservation" ;;
        cycle)
            ((n == 0)) && words="profile kbd-backlight charge-type" ;;
        auto)
            ((n == 0)) && words="on off status" ;;
        saver)
            ((n == 0)) && words="on off status" ;;
        preset)
            if ((n == 0)); then
                words="list apply save delete"
            elif ((n == 1)); then
                case ${args[0]} in
                    apply | delete | save) _ideapad_control_names presets; return ;;
                esac
            elif [[ ${args[0]} == save ]]; then
                local c vals=""
                for c in $controls; do vals+="$c= "; done
                words=$vals
            fi ;;
        keybinds)
            if ((n == 0)); then
                words="list all actions set add change disable remove reload apply setup"
            elif ((n == 1)); then
                case ${args[0]} in set) _ideapad_control_names actions; return ;; remove) _ideapad_control_names actions; return ;; esac
            fi ;;
    esac
    COMPREPLY=($(compgen -W "$words" -- "$cur"))
}

complete -F _ideapad_control ideapad-control
