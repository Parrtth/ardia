this_mac=""
this_mac_names() {
  local name
  printf '%s\n' localhost "$(hostname 2>/dev/null)" "$(hostname -s 2>/dev/null)"
  name=$(scutil --get LocalHostName 2>/dev/null) && printf '%s.local\n' "$name"
  ifconfig 2>/dev/null | awk '$1 == "inet" || $1 == "inet6" { sub(/^addr:/, "", $2); sub(/[%\/].*/, "", $2); print $2 }'
}
addresses_of() {
  local resolved pid tries=0
  case $1 in
    *:* | *[!0-9.]*) ;;
    *) return 0 ;;
  esac
  resolved=$(mktemp "${TMPDIR:-/tmp}/agent-run-resolve.XXXXXX") || return 0
  if command -v dscacheutil >/dev/null 2>&1; then
    dscacheutil -q host -a name "$1" >"$resolved" 2>/dev/null &
  elif command -v getent >/dev/null 2>&1; then
    getent ahosts "$1" >"$resolved" 2>/dev/null &
  else
    rm -f "$resolved"
    return 0
  fi
  pid=$!
  while kill -0 "$pid" 2>/dev/null && ((tries < 20)); do
    sleep 0.1
    tries=$((tries + 1))
  done
  kill "$pid" 2>/dev/null
  wait "$pid" 2>/dev/null
  awk '$1 == "ip_address:" || $1 == "ipv6_address:" { address = $2 } NF > 1 && $1 ~ /^[0-9A-Fa-f:.]+(%.*)?$/ { address = $1 } address != "" { sub(/%.*/, "", address); print tolower(address); address = "" }' "$resolved"
  rm -f "$resolved"
}
is_this_mac() {
  local name identity
  name=$(ssh -G "$1" 2>/dev/null | awk '$1 == "hostname" { print tolower($2) }')
  [[ -n "$name" ]] || return 1
  [[ -n "$this_mac" ]] || this_mac=$(this_mac_names | tr '[:upper:]' '[:lower:]')
  grep -qxF -- "$name" <<<"$this_mac" && return 0
  for identity in $(addresses_of "$name"); do
    grep -qxF -- "$identity" <<<"$this_mac" && return 0
  done
  return 1
}
