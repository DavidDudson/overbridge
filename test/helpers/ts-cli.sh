#!/bin/sh
# The TypeScript CLI as one program, for OVERBRIDGE_TS when the e2e suites drive the Rust `ob` binary.
exec bun "$(dirname "$0")/../../src/cli.ts" "$@"
