#!/usr/bin/env bash
# Tunes an ephemeral CI runner for throughput: disables online TRIM (nodiscard),
# defers kernel dirty-page writeback into RAM, enables parallel git checkout, and
# optionally preloads libeatmydata to turn fsync into a no-op on jobs that do not
# verify disk durability.
#
#   scripts/ci/tune-runner.sh [--eatmydata]
#   scripts/ci/tune-runner.sh -h
set -euo pipefail
case "${1:-}" in -h | --help) awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;; esac

eatmydata=false
while [ $# -gt 0 ]; do
  case "$1" in
    --eatmydata) eatmydata=true; shift ;;
    *) echo "tune-runner: unknown option '$1'" >&2; exit 64 ;;
  esac
done

os=$(uname -s)
sudo_cmd=()
if [ "${EUID:-$(id -u)}" -ne 0 ] && command -v sudo >/dev/null 2>&1; then
  sudo_cmd=(sudo -n)
fi

configure_git() {
  if [ "$os" = Linux ] || [ "$os" = Darwin ]; then
    if [ ${#sudo_cmd[@]} -gt 0 ] && "${sudo_cmd[@]}" git config --system checkout.workers 0 2>/dev/null; then
      return 0
    fi
  fi
  git config --system checkout.workers 0 2>/dev/null || git config --global checkout.workers 0 2>/dev/null || true
}

configure_git

if [ "$os" != Linux ]; then
  exit 0
fi

if [ ${#sudo_cmd[@]} -gt 0 ] || [ "${EUID:-$(id -u)}" -eq 0 ]; then
  "${sudo_cmd[@]}" mount -o remount,nodiscard / 2>/dev/null || true
  "${sudo_cmd[@]}" sysctl -q -w \
    vm.dirty_background_ratio=50 \
    vm.dirty_ratio=80 \
    vm.dirty_expire_centisecs=60000 \
    vm.dirty_writeback_centisecs=60000 2>/dev/null || true
fi

if [ "$eatmydata" != true ]; then
  exit 0
fi

if ! command -v apt-get >/dev/null 2>&1; then
  exit 0
fi

if ! command -v eatmydata >/dev/null 2>&1; then
  apt_opts=(
    -o Acquire::Retries=2
    -o Acquire::http::Timeout=20
    -o Acquire::Languages=none
    -o Acquire::PDiffs=false
    -o Acquire::IndexTargets::deb::DEP-11::DefaultEnabled=false
    -o Acquire::IndexTargets::deb::DEP-11-icons::DefaultEnabled=false
    -o Acquire::IndexTargets::deb::DEP-11-icons-small::DefaultEnabled=false
    -o Acquire::IndexTargets::deb::DEP-11-icons-hidpi::DefaultEnabled=false
    -o Acquire::IndexTargets::deb::CNF::DefaultEnabled=false
    -o DPkg::Options::=--force-unsafe-io
  )
  if ! "${sudo_cmd[@]}" env DEBIAN_FRONTEND=noninteractive apt-get "${apt_opts[@]}" install -y -qq --no-install-recommends eatmydata >/dev/null 2>&1; then
    sources=()
    if [ -r /etc/apt/sources.list.d/ubuntu.sources ]; then
      sources=(-o Dir::Etc::sourcelist=/etc/apt/sources.list.d/ubuntu.sources -o Dir::Etc::sourceparts=-)
    fi
    "${sudo_cmd[@]}" apt-get "${apt_opts[@]}" "${sources[@]}" update -qq >/dev/null 2>&1 || true
    "${sudo_cmd[@]}" env DEBIAN_FRONTEND=noninteractive apt-get "${apt_opts[@]}" install -y -qq --no-install-recommends eatmydata >/dev/null 2>&1 || true
  fi
fi

library=$(dpkg -L libeatmydata1 2>/dev/null | awk '/\/libeatmydata\.so(\.1)?$/ && !found { print; found = 1 }' || true)
if [ -n "$library" ] && [ -r "$library" ] && LD_PRELOAD="$library" grep -q libeatmydata /proc/self/maps 2>/dev/null; then
  if [ -n "${GITHUB_ENV:-}" ] && [[ ":${LD_PRELOAD:-}:" != *":$library:"* ]]; then
    echo "LD_PRELOAD=${library}${LD_PRELOAD:+:$LD_PRELOAD}" >> "$GITHUB_ENV"
  fi
  echo "tune-runner: enabled eatmydata ($library)"
fi
