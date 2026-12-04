#!/bin/sh
# Invoke from a repository's post-commit hook with CORPUSBRAIN_DB set.
case ${CORPUSBRAIN_DB:-} in
    /*) "${CORPUSBRAIN_BIN:-corpusbrain}" "$CORPUSBRAIN_DB" --import-git . ;;
esac
