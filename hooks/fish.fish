# Source from an interactive Fish shell with CORTEXOS_DB set to an absolute path.
if not status is-interactive; or not string match -q '/*' -- "$CORTEXOS_DB"
    return
end

function __cortexos_fish_start --on-event fish_preexec
    set -g __cortexos_fish_started (date +%s.%N)
    set -g __cortexos_fish_cwd "$PWD"
end

function __cortexos_fish_end --on-event fish_postexec
    set -l command_status $status
    set -l binary cortexos
    if set -q CORTEXOS_BIN[1]
        set binary "$CORTEXOS_BIN"
    end
    if set -q __cortexos_fish_started[1]
        printf '%s' "$argv[1]" | "$binary" "$CORTEXOS_DB" --capture-shell \
            "$command_status" "$__cortexos_fish_cwd" "$__cortexos_fish_started" (date +%s.%N)
        set -e __cortexos_fish_started
        set -e __cortexos_fish_cwd
    end
end
