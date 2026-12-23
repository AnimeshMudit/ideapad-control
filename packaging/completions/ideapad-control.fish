# fish completion for ideapad-control

set -l __ic_cmds status report doctor controls set toggle cycle keybinds auto saver notify bench preset insights history

function __ic_values
    switch $argv[1]
        case profile
            printf '%s\n' power-saver balanced performance
        case conservation cpu-boost fn-lock usb-charging
            printf '%s\n' on off
        case charge-type
            printf '%s\n' fast standard long-life
        case kbd-backlight
            printf '%s\n' off low high
    end
end

# The non-flag words typed so far after "ideapad-control" (the command and its arguments).
function __ic_words
    set -l skip 0
    for w in (commandline -opc)[2..-1]
        if test $skip -eq 1
            set skip 0
            continue
        end
        switch $w
            case --bus --root --window --name --load --core --seconds
                set skip 1
            case '-*'
            case '*'
                echo $w
        end
    end
end

function __ic_at -a n cmd
    set -l w (__ic_words)
    test (count $w) -eq $n; and test "$w[1]" = "$cmd"
end

function __ic_no_command
    test (count (__ic_words)) -eq 0
end

complete -c ideapad-control -f

# Commands and flags
complete -c ideapad-control -n __ic_no_command -a "$__ic_cmds"
complete -c ideapad-control -l json -d 'Machine-readable output'
complete -c ideapad-control -l load -x -a 'one all fast compact' -d 'What the clock test loads'
complete -c ideapad-control -l core -x -d 'Processor for a one-core test'
complete -c ideapad-control -l seconds -x -d 'Length of the clock test'
complete -c ideapad-control -l csv -d 'CSV output'
complete -c ideapad-control -l window -x -d 'History window in seconds'
complete -c ideapad-control -l dry-run -d 'Show what would change, change nothing'
complete -c ideapad-control -l force -d 'Take over a key combination another bind uses'
complete -c ideapad-control -l name -x -d 'Name for a custom shortcut'
complete -c ideapad-control -l details -d 'Show the technical detail under each shortcut'
complete -c ideapad-control -l direct -d 'Do not use the daemon'
complete -c ideapad-control -l bus -x -a 'system session' -d 'Which D-Bus bus'
complete -c ideapad-control -l root -r -d 'Use a fake sysfs tree (testing)'
complete -c ideapad-control -s h -l help -d 'Show help'

# set <control> <value>
complete -c ideapad-control -n '__ic_at 1 set' -a 'conservation profile charge-type cpu-boost kbd-backlight fn-lock usb-charging'
complete -c ideapad-control -n '__ic_at 2 set' -a '(__ic_values (__ic_words)[2])'

# toggle / cycle
complete -c ideapad-control -n '__ic_at 1 toggle' -a 'auto cpu-boost fn-lock usb-charging conservation'
complete -c ideapad-control -n '__ic_at 1 cycle' -a 'profile kbd-backlight charge-type'

# auto / saver
complete -c ideapad-control -n '__ic_at 1 auto' -a 'on off status'
complete -c ideapad-control -n '__ic_at 1 saver' -a 'on off status'

# preset
complete -c ideapad-control -n '__ic_at 1 preset' -a 'list apply save delete'
complete -c ideapad-control -n '__ic_at 2 preset; and contains -- (__ic_words)[2] apply delete save' -a '(ideapad-control __complete presets 2>/dev/null)'

# keybinds
complete -c ideapad-control -n '__ic_at 1 keybinds' -a 'list all actions set add change disable remove reload apply setup'
complete -c ideapad-control -n '__ic_at 2 keybinds; and contains -- (__ic_words)[2] set remove' -a '(ideapad-control __complete actions 2>/dev/null)'
