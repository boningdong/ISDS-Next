#!/bin/sh
set -eu
umask 077
cd -P "$(dirname "$0")/../.."
exec python3 -B -m harness.command "$@"
