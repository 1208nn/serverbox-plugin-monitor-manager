set -u
me=$(id -un)
init=none
if [ -d /run/systemd/system ] && command -v systemctl >/dev/null 2>&1; then init=systemd
elif command -v rc-update >/dev/null 2>&1 && command -v rc-service >/dev/null 2>&1 &&
     command -v openrc-run >/dev/null 2>&1; then init=openrc
fi
resolve() {
  case "$1" in
    system)
      owner=root; dir=/opt/server-box-monitor
      # system means whichever form this machine runs services with.
      if [ "$init" = openrc ]; then target_out=openrc; mode=openrc; unit=/etc/init.d/server-box-monitor
      else target_out=system; mode=system; unit=/etc/systemd/system/server_box_monitor.service
      fi ;;
    openrc) target_out=openrc; owner=root; mode=openrc; dir=/opt/server-box-monitor
            unit=/etc/init.d/server-box-monitor ;;
    user:*)
      owner=${1#user:}; target_out="user:$owner"
      home=$(awk -F: -v u="$owner" '$1==u {print $6; exit}' /etc/passwd)
      if [ -z "$owner" ] || [ -z "$home" ]; then mode=none dir= unit=; return; fi
      mode=user; dir="$home/.local/share/server-box-monitor"
      unit="$home/.config/systemd/user/server_box_monitor.service" ;;
    *) target_out=user; owner=$me; mode=user
       dir="${XDG_DATA_HOME:-$HOME/.local/share}/server-box-monitor"
       unit="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/server_box_monitor.service" ;;
  esac
}
# A recorded target is the only one probed: guessing past it shows one
# account's service as another's.
if [ -n "${TARGET:-}" ]; then set -- "$TARGET"; else set -- user system openrc; fi
for t in "$@"; do resolve "$t"; [ -f "$unit" ] && break; done
if [ -f "$unit" ]; then
  case "$mode" in
    openrc)
      w=$(sed -n 's/^directory="\(.*\)"$/\1/p' "$unit" 2>/dev/null | head -n1); [ -n "$w" ] && dir=$w
      o=$(sed -n 's/^command_user="\(.*\)"$/\1/p' "$unit" 2>/dev/null | head -n1); [ -n "$o" ] && owner=$o ;;
    user)
      if [ "$owner" = "$me" ]; then
        w=$(sed -n 's/^WorkingDirectory=//p' "$unit" 2>/dev/null | head -n1 | tr -d '\r"'); [ -n "$w" ] && dir=$w
      fi ;;
  esac
elif [ -z "${KNOWN:-}" ]; then
  mode=none
fi
running=0
case "$mode" in
  user)
    if [ "$owner" = "$me" ]; then
      XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-/run/user/$(id -u)} systemctl --user is-active --quiet server_box_monitor.service && running=1
    elif pgrep -u "$owner" -f -- "^$dir/server_box_monitor serve$" >/dev/null 2>&1; then
      running=1
    fi ;;
  system) systemctl is-active --quiet server_box_monitor.service && running=1 ;;
  openrc) { rc-service server-box-monitor status || pgrep -u "$owner" -f -- "^$dir/server_box_monitor serve$"; } >/dev/null 2>&1 && running=1 ;;
esac
version=""
if [ "$mode" != none ] && [ -x "$dir/server_box_monitor" ]; then
  # Only a binary owned by this account or root: anyone else's runs their code.
  u=$(stat -c %u "$dir/server_box_monitor" 2>/dev/null || stat -f %u "$dir/server_box_monitor" 2>/dev/null)
  case "$u" in
    "$(id -u)"|0) v=$("$dir/server_box_monitor" --version 2>/dev/null | head -n1); version=${v#* } ;;
  esac
fi
tailscale=0
command -v tailscale >/dev/null 2>&1 && tailscale=1
printf 'mode=%s\ntarget=%s\ndir=%s\nowner=%s\nrunning=%s\nversion=%s\ntailscale=%s\ninit=%s\nme=%s\n' "$mode" "$target_out" "$dir" "$owner" "$running" "$version" "$tailscale" "$init" "$me"
