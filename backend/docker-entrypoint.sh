#!/bin/sh
set -eu

install -d -m 0700 -o rms -g rms /var/lib/rms/credentials
gosu rms icpc-check-in-backend migrate
exec gosu rms icpc-check-in-backend "$@"
