#!/bin/sh
set -eu
umask 077
ulimit -c 0
XDG_RUNTIME_DIR=$(mktemp -d)
export XDG_RUNTIME_DIR
export GTK_MODULES=gail:atk-bridge
exec dbus-run-session -- xvfb-run -a -s '-nolisten tcp -screen 0 1600x1000x24' python3 -B -m harness.container.preflight
