#!/bin/sh
# Stands in for a holder that never answers; $3 is the holders directory.
echo $$ >"$3/pid"
exec sleep 60
