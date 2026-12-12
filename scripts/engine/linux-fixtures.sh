#!/usr/bin/env bash
set -uo pipefail
usage='usage: scripts/engine/linux-fixtures.sh [--shard I/N | --only FILE,FILE...] [--jobs N] [--logs DIR]'
jobs=$(nproc 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null || echo 4)
logs=""
only=""
shard=1
shards=1
while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help) echo "$usage"; exit 0 ;;
    --jobs) jobs=$2; shift 2 ;;
    --logs) logs=$2; shift 2 ;;
    --only) only=$2; shift 2 ;;
    --shard) case "$2" in */*) shard=${2%/*}; shards=${2#*/} ;; *) echo "$usage" >&2; exit 64 ;; esac; shift 2 ;;
    *) echo "$usage" >&2; exit 64 ;;
  esac
done
if ! [[ "$shard" =~ ^[0-9]+$ && "$shards" =~ ^[0-9]+$ ]] || [ "$shard" -lt 1 ] || [ "$shard" -gt "$shards" ]; then
  echo "$usage" >&2
  exit 64
fi
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root" || exit 1
[ -n "$logs" ] || logs=$(mktemp -d)
mkdir -p "$logs"
logs=$(cd "$logs" && pwd)
export PYTHONDONTWRITEBYTECODE=1
failed=()
names=()

start() {
  local name=$1
  shift
  names+=("$name")
  (
    started=$(date +%s)
    timeout 900 "$@" >"$logs/$name.log" 2>&1
    echo "$? $(( $(date +%s) - started ))" >"$logs/$name.status"
  ) &
}

report() {
  wait
  local name status seconds
  for name in "${names[@]}"; do
    read -r status seconds <"$logs/$name.status"
    if [ "$status" -eq 0 ]; then
      echo "ok    ${seconds}s  $name"
    else
      echo "FAIL  ${seconds}s  $name (exit $status, $logs/$name.log)"
      tail -40 "$logs/$name.log" | sed 's/^/      /'
      failed+=("$name")
    fi
  done
  names=()
}

mine() {
  awk -v shard="$shard" -v shards="$shards" '(NR - 1) % shards == shard - 1'
}

if [ -n "$only" ]; then
  IFS=, read -ra picked <<<"$only"
  for file in "${picked[@]}"; do
    [ "${#names[@]}" -lt "$jobs" ] || report
    [ -f "$file" ] || { echo "no fixture module $file" >&2; exit 64; }
    name=${file//\//-}
    # shellcheck disable=SC2016
    case "$file" in
      engine/ardiacore-linux/tests/*.py) start "$name" bash -c 'cd "$1" && exec python3 -m unittest "$2"' bash "$(dirname "$file")" "$(basename "$file" .py)" ;;
      *.py) start "$name" python3 -m unittest discover -s "$(dirname "$file")" -p "$(basename "$file")" ;;
      *.mjs) start "$name" node --test "$file" ;;
      *) echo "$usage" >&2; exit 64 ;;
    esac
  done
  report
  if [ "${#failed[@]}" -gt 0 ]; then
    echo "failed: ${failed[*]}"
    exit 1
  fi
  echo "the ${#picked[@]} Linux engine fixture modules this change reaches passed"
  exit 0
fi

chromium_modules=""
if [ -d engine/chromium/src/chrome/browser/ardia/tests ]; then
  chromium_modules=$(cd engine/chromium/src/chrome/browser/ardia/tests && find . -maxdepth 1 -name 'test_*.py' -exec basename {} \; | sort | mine)
fi
suites=$(printf '%s\n' patches-build-tests:engine/patches/build/tests ardiacore-desktop-tests:engine/ardiacore-desktop/tests | mine)
modules=""
if [ -d engine/ardiacore-linux/tests ]; then
  modules=$(cd engine/ardiacore-linux/tests && find . -maxdepth 1 -name 'test_*.py' -exec basename {} .py \; | sort | mine)
fi
tasks() {
  local suite module
  for module in $chromium_modules; do
    printf 'chromium chromium-ardia-%s %s\n' "${module%.py}" "$module"
  done
  for suite in $suites; do
    [ -d "${suite#*:}" ] || continue
    printf 'suite %s %s\n' "${suite%%:*}" "${suite#*:}"
  done
  if [ -f engine/ardiacore-linux/tests/bootstrap.test.mjs ]; then
    printf 'node ardiacore-linux-bootstrap engine/ardiacore-linux/tests/bootstrap.test.mjs\n'
  fi
  for module in $modules; do
    printf 'module ardiacore-linux-%s %s\n' "$module" "$module"
  done
}
started=$(date +%s)
# shellcheck disable=SC2016
results=$(tasks | xargs -P "$jobs" -L 1 sh -c '
  logs=$1 kind=$2 name=$3 target=$4
  begun=$(date +%s)
  case "$kind" in
    chromium) timeout 900 python3 -m unittest discover -s engine/chromium/src/chrome/browser/ardia/tests -p "$target" ;;
    suite) timeout 900 python3 -m unittest discover -s "$target" ;;
    node) timeout 900 node --test "$target" ;;
    module) cd engine/ardiacore-linux/tests && timeout 600 python3 -m unittest "$target" ;;
  esac >"$logs/$name.log" 2>&1
  status=$?
  echo "$status $kind $name $(( $(date +%s) - begun )) $(date +%s)"' sh "$logs")

for name in $(tasks | awk '{ print $2 }'); do
  if ! awk -v name="$name" '$3 == name { found = 1 } END { exit !found }' <<<"$results"; then
    echo "FAIL  $name reported no result, so it never ran or its runner died ($logs/$name.log)"
    failed+=("$name")
  fi
done

while read -r status kind name seconds _; do
  [ -n "$status" ] || continue
  if [ "$status" -eq 0 ]; then
    echo "ok    ${seconds}s  $name"
  else
    echo "FAIL  ${seconds}s  $name (exit $status, $logs/$name.log)"
    tail -40 "$logs/$name.log" | sed 's/^/      /'
    failed+=("$name")
  fi
done <<<"$(awk '$2 != "module" && $2 != "chromium"' <<<"$results")"

if [ -n "$chromium_modules" ]; then
  chromium_results=$(awk '$2 == "chromium"' <<<"$results")
  chromium_expected=$(wc -w <<<"$chromium_modules" | tr -d ' ')
  chromium_reported=$(awk 'NF { count++ } END { print count + 0 }' <<<"$chromium_results")
  chromium_failures=$(awk '$1 != 0 { print $3 }' <<<"$chromium_results")
  if [ -z "$chromium_failures" ] && [ "$chromium_reported" -eq "$chromium_expected" ]; then
    finished=$(awk 'BEGIN { last = 0 } $5 > last { last = $5 } END { print last }' <<<"$chromium_results")
    echo "ok    $(( finished - started ))s  chromium-ardia-tests"
    sort -k4,4nr <<<"$chromium_results" | awk 'NR <= 5 { sub(/^chromium-ardia-/, "", $3); print "        " $4 "s  " $3 }'
  else
    for name in $chromium_failures; do
      echo "FAIL  chromium-ardia-tests ${name#chromium-ardia-} ($logs/$name.log)"
      tail -40 "$logs/$name.log" | sed 's/^/      /'
      failed+=("$name")
    done
  fi
fi

if [ -n "$modules" ]; then
  module_results=$(awk '$2 == "module"' <<<"$results")
  module_expected=$(wc -w <<<"$modules" | tr -d ' ')
  module_reported=$(awk 'NF { count++ } END { print count + 0 }' <<<"$module_results")
  module_failures=$(awk '$1 != 0 { print $3 }' <<<"$module_results")
  if [ -z "$module_failures" ] && [ "$module_reported" -eq "$module_expected" ]; then
    finished=$(awk 'BEGIN { last = 0 } $5 > last { last = $5 } END { print last }' <<<"$module_results")
    echo "ok    $(( finished - started ))s  ardiacore-linux-tests ($(wc -l <<<"$module_results" | tr -d ' ') modules, shard $shard of $shards)"
    sort -k4,4nr <<<"$module_results" | awk 'NR <= 5 { sub(/^ardiacore-linux-/, "", $3); print "        " $4 "s  " $3 }'
  else
    for name in $module_failures; do
      echo "FAIL  ardiacore-linux-tests ${name#ardiacore-linux-} ($logs/$name.log)"
      tail -40 "$logs/$name.log" | sed 's/^/      /'
      failed+=("$name")
    done
  fi
fi

if [ "${#failed[@]}" -gt 0 ]; then
  echo "failed: ${failed[*]}"
  exit 1
fi
echo "all Linux engine fixtures passed (shard $shard of $shards)"
