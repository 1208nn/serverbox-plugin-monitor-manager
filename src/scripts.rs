/// Reads the target's unit only where the unit can be trusted: the login
/// account's own, or the root-owned one. Another account's unit is writable by
/// that account, so its `WorkingDirectory` never becomes a path a root command
/// uses — `user:<name>` paths are derived from /etc/passwd instead — and KNOWN
/// (the host recorded an install there) keeps an unreadable 700 home from
/// reading as "not installed".
///
/// shortcut: another account's `XDG_DATA_HOME` location is gone with the unit,
/// so its config.toml is only found at the default path; upgrade/uninstall
/// still land correctly because the installer reads that account's own unit.
pub(crate) const DETECT: &str = r#"set -u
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
      # The one system install, in whichever form this machine keeps services.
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
# Only an empty record falls back to whatever else is on the machine: guessing
# past a recorded target shows one account's service as another's.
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
"#;

/// Only return panel fields; config.toml can also contain secrets.
pub(crate) const READ_CONFIG: &str = r#"set -eu
IFS= read -r path
[ -f "$path" ] || exit 0
awk -F= '
  { sub(/#.*/, ""); gsub(/[[:space:]]/, "") }
  /^\[/ { section=$0; next }
  section=="[server]" && ($1=="host" || $1=="port") {
    gsub(/["\047]/, "", $2); print $1 "=" $2
  }
  section=="[remote_access]" && $1=="allow_insecure" { print "insecure=" $2 }
' "$path"
"#;

pub(crate) const SERVE_STATUS: &str = "tailscale serve status --json";

pub(crate) const USERS: &str = r#"set -u
printf 'WHO\t%s\n' "$(id -un)"
awk -F: '$3>=1000 && $3<65534 && $6!="" {print $1}' /etc/passwd
"#;

/// First stdin line is the absolute config path, the rest is the new content.
pub(crate) const WRITE_CONFIG: &str = r#"set -eu
IFS= read -r path
# A symlinked config belongs to whatever manages it; replace its target, not
# the link.
if [ -L "$path" ]; then path=$(readlink -f "$path"); [ -n "$path" ] || exit 1; fi
own=; mode=600
if [ -f "$path" ]; then
  own=$(stat -c '%u:%g' "$path" 2>/dev/null || stat -f '%u:%g' "$path")
  mode=$(stat -c '%a' "$path" 2>/dev/null || stat -f '%Lp' "$path")
  cp -p "$path" "$path.serverbox.bak"
fi
t=$(mktemp "$path.sbtmp.XXXXXX")
trap 'rm -f "$t"' EXIT
cat > "$t"
[ -n "$own" ] && chown "$own" "$t"
chmod "$mode" "$t"
mv -f "$t" "$path"
printf 'OK\n'
"#;

/// First stdin line is the app directory; prints the initial admin credentials
/// and deletes the file, so nothing is left on disk after the one read. The
/// file only goes once something that looks like a password came out of it.
pub(crate) const TAKE_CREDENTIALS: &str = r#"set -u
IFS= read -r dir
f="$dir/initial-admin-credentials.txt"
out=$(cat "$f" 2>/dev/null) || exit 0
[ -n "$out" ] || exit 0
printf '%s\n' "$out"
case "$out" in
  *password:*) rm -f "$f" ;;
esac
"#;

pub(crate) const RESTART_USER: &str = r#"set -eu
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
systemctl --user restart server_box_monitor.service
"#;
pub(crate) const RESTART_SYSTEM: &str = "set -eu\nsystemctl restart server_box_monitor.service\n";
pub(crate) const RESTART_OPENRC: &str = "set -eu\nrc-service server-box-monitor restart\n";

pub(crate) const RANDOM_PASSWORD: &str =
    "set -u\nLC_ALL=C tr -dc 'A-Za-z0-9' </dev/urandom | head -c 24\n";

pub(crate) const RESET_CMD: &str = "./server_box_monitor password --password-env SBM_PW";
