#!/bin/sh
# Prefer rustup proxies when an asdf installation shadows the pinned toolchain.
set -eu
if [ -x "$HOME/.cargo/bin/rustup" ]; then
  PATH="$HOME/.cargo/bin:$PATH"
  export PATH
fi

# The first argument that is neither an option nor the value of one.
subcommand() {
  value=
  for argument; do
    if [ -n "$value" ]; then
      value=
      continue
    fi
    case $argument in
      --config | --color | -C | -Z) value=next ;;
      -* | +*) ;;
      *)
        printf '%s' "$argument"
        return
        ;;
    esac
  done
}

# Tests run isolated from the user's agent CLIs and Git configuration. Cargo
# starts the runner separately for each test executable; no environment mutation
# occurs after libtest starts its threads.
case $(subcommand "$@") in
  test | t)
    script_root=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
    runner_config=$(python3 -B -c 'import json,sys; print("target.\"cfg(all())\".runner=" + json.dumps(["python3", "-B", sys.argv[1]]))' "$script_root/tests/support/run_test.py")
    case $1 in
      +*) # rustup takes the toolchain only as the first argument.
        toolchain=$1
        shift
        exec cargo "$toolchain" --config "$runner_config" "$@"
        ;;
    esac
    exec cargo --config "$runner_config" "$@"
    ;;
esac
exec cargo "$@"
