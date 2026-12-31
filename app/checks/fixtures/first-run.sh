#!/bin/sh
# SPDX-FileCopyrightText: 2026-Present cornball.ai
# SPDX-License-Identifier: AGPL-3.0-or-later
set -eu
if [ "$HC_SESSION" = welcome ]; then
    test "$XDG_RUNTIME_DIR" != "$TEST_ROOT/run"
    test "$XDG_STATE_HOME" != "$TEST_ROOT/state"
    cp "$HERDR_APP_HOME/layouts/welcome.json" "$TEST_ROOT/menu"
    if [ "$RESPONSE" = cancel ]; then exit 0; fi
    case "$RESPONSE" in
        separate) echo null ;;
        existing) echo '"default"' ;;
        bogus) echo '"untrusted"' ;;
        replace)
            echo '{"id":"22222222222222222222222222222222"}' \
                > "$TEST_ROOT/state/herdr-core/default/core.json"
            echo '"default"' ;;
        *) exit 3 ;;
    esac > "$HERDR_APP_HOME/choice"
    exit 0
fi
if [ -n "${CEREBRO_DEVELOPMENT:-}" ]; then
    root="$TEST_ROOT/data/cerebro-development"
    test "$CEREBRO_DEVELOPMENT" = "$root"
    test "$HOME" = "$root/home"
    test "$XDG_DATA_HOME" = "$root/data"
    test "$XDG_STATE_HOME" = "$root/state"
    test "$XDG_CACHE_HOME" = "$root/cache"
    test "$HERDR_APP_HOME" = "$root/config/cerebro/herdr"
    test "$XDG_RUNTIME_DIR" = "$TEST_ROOT/run/cerebro-dev"
    touch "$TEST_ROOT/dev"
else
    echo "$HC_SESSION" > "$TEST_ROOT/launched"
fi
mkdir -p "$HERDR_APP_HOME/layouts"
echo '{"id":"main","type":"block","content":{"tab":"active"}}' > "$HERDR_APP_HOME/layouts/main.json"
echo '{"spaces":[]}'
