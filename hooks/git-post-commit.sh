#!/bin/sh
# Invoke from a repository's post-commit hook with CORTEXOS_DB set.
case ${CORTEXOS_DB:-} in
    /*) "${CORTEXOS_BIN:-cortexos}" "$CORTEXOS_DB" --import-git . ;;
esac
