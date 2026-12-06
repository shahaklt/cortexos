# Source from an interactive Zsh shell with CORTEXOS_DB set to an absolute path.
[[ -o interactive && ${CORTEXOS_DB:-} == /* ]] || return 0
zmodload zsh/datetime || return
[[ ${__cortexos_zsh_loaded:-} == 1 ]] && return 0
typeset -g __cortexos_zsh_loaded=1

__cortexos_zsh_start() {
    typeset -g __cortexos_zsh_command=$1 __cortexos_zsh_started=$EPOCHREALTIME __cortexos_zsh_cwd=$PWD
}

__cortexos_zsh_end() {
    local command_status=$?
    if [[ -n ${__cortexos_zsh_started:-} ]]; then
        printf '%s' "$__cortexos_zsh_command" | "${CORTEXOS_BIN:-cortexos}" "$CORTEXOS_DB" \
            --capture-shell "$command_status" "$__cortexos_zsh_cwd" "$__cortexos_zsh_started" "$EPOCHREALTIME"
        unset __cortexos_zsh_command __cortexos_zsh_started __cortexos_zsh_cwd
    fi
    return 0
}

preexec_functions+=(__cortexos_zsh_start)
precmd_functions=(__cortexos_zsh_end "${precmd_functions[@]}")
