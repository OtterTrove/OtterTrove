#!/bin/sh
set -eu
base=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)
explicit_data=false
for arg do
  case "$arg" in
    --data-dir|--data-dir=*) explicit_data=true ;;
  esac
done
if [ "$explicit_data" = false ]; then
  data_home=${XDG_DATA_HOME:-$HOME/.local/share}
  set -- --data-dir "$data_home/OtterTrove" "$@"
fi
exec "$base/ottertrove-engine" serve --dist "$base/ui" \
  --worker-python "$base/worker/ottertrove-worker" \
  --worker-script "$base/worker/ottertrove-worker" "$@"
