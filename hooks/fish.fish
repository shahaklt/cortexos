# Source from an interactive Fish shell with CORPUSBRAIN_DB set to an absolute path.
if not status is-interactive; or not string match -q '/*' -- "$CORPUSBRAIN_DB"
    return
end

function __corpusbrain_fish_start --on-event fish_preexec
    set -g __corpusbrain_fish_started (date +%s.%N)
    set -g __corpusbrain_fish_cwd "$PWD"
end

function __corpusbrain_fish_end --on-event fish_postexec
    set -l command_status $status
    set -l binary corpusbrain
    if set -q CORPUSBRAIN_BIN[1]
        set binary "$CORPUSBRAIN_BIN"
    end
    if set -q __corpusbrain_fish_started[1]
        printf '%s' "$argv[1]" | "$binary" "$CORPUSBRAIN_DB" --capture-shell \
            "$command_status" "$__corpusbrain_fish_cwd" "$__corpusbrain_fish_started" (date +%s.%N)
        set -e __corpusbrain_fish_started
        set -e __corpusbrain_fish_cwd
    end
end
