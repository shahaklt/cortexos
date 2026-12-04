# Source from an interactive Bash 5+ shell with CORPUSBRAIN_DB set to an absolute path.
# PS0 initializes the timestamp in the current shell without emitting text.
[[ $- == *i* && ${CORPUSBRAIN_DB:-} == /* ]] || return 0
[[ ${__corpusbrain_bash_loaded:-} == 1 ]] && return 0
__corpusbrain_bash_loaded=1
__corpusbrain_empty=x
__corpusbrain_last_history=0

__corpusbrain_bash_prompt() {
    local status=$? started=${__corpusbrain_started:-}
    unset __corpusbrain_started
    if [[ -n $started && -o history ]]; then
        local command history_line number
        history_line=$(HISTTIMEFORMAT= history 1)
        read -r number _ <<< "$history_line"
        if [[ -n $number && $number != "$__corpusbrain_last_history" ]]; then
            __corpusbrain_last_history=$number
            command=$(fc -ln -1)
            printf '%s' "$command" | "${CORPUSBRAIN_BIN:-corpusbrain}" "$CORPUSBRAIN_DB" \
                --capture-shell "$status" "$PWD" "$started" "$EPOCHREALTIME"
        fi
    else
        local history_line
        history_line=$(HISTTIMEFORMAT= history 1)
        read -r __corpusbrain_last_history _ <<< "$history_line"
    fi
    return "$status"
}

# Arithmetic expansion evaluates the timestamp assignment and yields zero.
PS0='${__corpusbrain_empty:0:0*${__corpusbrain_started:=$EPOCHSECONDS}}'"${PS0:-}"
if [[ $(declare -p PROMPT_COMMAND 2>/dev/null) == 'declare -a '* ]]; then
    PROMPT_COMMAND=(__corpusbrain_bash_prompt "${PROMPT_COMMAND[@]}")
else
    PROMPT_COMMAND="__corpusbrain_bash_prompt${PROMPT_COMMAND:+; $PROMPT_COMMAND}"
fi
