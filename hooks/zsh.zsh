# Source from an interactive Zsh shell with CORPUSBRAIN_DB set to an absolute path.
[[ -o interactive && ${CORPUSBRAIN_DB:-} == /* ]] || return 0
zmodload zsh/datetime || return
[[ ${__corpusbrain_zsh_loaded:-} == 1 ]] && return 0
typeset -g __corpusbrain_zsh_loaded=1

__corpusbrain_zsh_start() {
    typeset -g __corpusbrain_zsh_command=$1 __corpusbrain_zsh_started=$EPOCHREALTIME __corpusbrain_zsh_cwd=$PWD
}

__corpusbrain_zsh_end() {
    local command_status=$?
    if [[ -n ${__corpusbrain_zsh_started:-} ]]; then
        printf '%s' "$__corpusbrain_zsh_command" | "${CORPUSBRAIN_BIN:-corpusbrain}" "$CORPUSBRAIN_DB" \
            --capture-shell "$command_status" "$__corpusbrain_zsh_cwd" "$__corpusbrain_zsh_started" "$EPOCHREALTIME"
        unset __corpusbrain_zsh_command __corpusbrain_zsh_started __corpusbrain_zsh_cwd
    fi
    return 0
}

preexec_functions+=(__corpusbrain_zsh_start)
precmd_functions=(__corpusbrain_zsh_end "${precmd_functions[@]}")
