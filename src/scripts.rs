pub(crate) const INSTALL_URL: &str =
    "https://raw.githubusercontent.com/lollipopkit/ServerBox/main/monitor/install.sh";

pub(crate) const DETECT: &str = r#"set -u
me=$(id -un)
resolve() {
  case "$1" in
    system) target_out=system; owner=root; mode=system; dir=/opt/server-box-monitor
            unit=/etc/systemd/system/server_box_monitor.service ;;
    openrc) target_out=openrc; owner=root; mode=openrc; dir=/opt/server-box-monitor
            unit=/etc/init.d/server-box-monitor ;;
    user:*) target_out=$1; owner=${1#user:}; mode=user
            home=$(awk -F: -v u="$owner" '$1==u {print $6; exit}' /etc/passwd)
            dir="$home/.local/share/server-box-monitor"
            unit="$home/.config/systemd/user/server_box_monitor.service" ;;
    *) target_out=user; owner=$me; mode=user
       dir="${XDG_DATA_HOME:-$HOME/.local/share}/server-box-monitor"
       unit="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/server_box_monitor.service" ;;
  esac
}
for t in "${TARGET:-user}" user system openrc; do
  resolve "$t"
  [ -f "$unit" ] && break
done
if [ -f "$unit" ]; then
  if [ "$mode" = openrc ]; then
    w=$(sed -n 's/^directory="\(.*\)"$/\1/p' "$unit" 2>/dev/null | head -n1); [ -n "$w" ] && dir=$w
    o=$(sed -n 's/^command_user="\(.*\)"$/\1/p' "$unit" 2>/dev/null | head -n1); [ -n "$o" ] && owner=$o
  else
    w=$(sed -n 's/^WorkingDirectory=//p' "$unit" 2>/dev/null | head -n1 | tr -d '\r"'); [ -n "$w" ] && dir=$w
  fi
else
  mode=none
fi
running=0
case "$mode" in
  user)
    if [ "$owner" = "$me" ]; then
      XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-/run/user/$(id -u)} systemctl --user is-active --quiet server_box_monitor.service && running=1
    else
      pgrep -u "$owner" -f server_box_monitor >/dev/null 2>&1 && running=1
    fi ;;
  system) systemctl is-active --quiet server_box_monitor.service && running=1 ;;
  openrc) { rc-service server-box-monitor status || pgrep -u "$owner" -f server_box_monitor; } >/dev/null 2>&1 && running=1 ;;
esac
version=""
if [ "$mode" != none ] && [ -x "$dir/server_box_monitor" ]; then
  v=$("$dir/server_box_monitor" --version 2>/dev/null | head -n1)
  case "$v" in *" "*) version=${v#* } ;; *) version=$v ;; esac
fi
initial=0
if [ "$mode" != none ] && [ -f "$dir/initial-admin-credentials.txt" ]; then initial=1; fi
tailscale=0
command -v tailscale >/dev/null 2>&1 && tailscale=1
init=none
if [ -d /run/systemd/system ] && command -v systemctl >/dev/null 2>&1; then init=systemd
elif command -v rc-update >/dev/null 2>&1 && command -v rc-service >/dev/null 2>&1 &&
     command -v openrc-run >/dev/null 2>&1; then init=openrc
fi
printf 'mode=%s\ntarget=%s\ndir=%s\nowner=%s\nrunning=%s\nversion=%s\ntailscale=%s\ninit=%s\nme=%s\ninitial=%s\n' "$mode" "$target_out" "$dir" "$owner" "$running" "$version" "$tailscale" "$init" "$me" "$initial"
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

pub(crate) const SERVE_STATUS: &str = r#"if ips=$(tailscale ip 2>/dev/null) && sockets=$(ss -Hltn "sport = :$port" 2>/dev/null); then
  printf '%s\n%s\n' "$ips" "$sockets"
fi
printf '%s\n' '---'
tailscale serve status --json
"#;

pub(crate) const USERS: &str = r#"set -u
printf 'WHO\t%s\n' "$(id -un)"
awk -F: '($3==0 || ($3>=1000 && $3<65534)) && $6!="" {print $1}' /etc/passwd
"#;

/// First stdin line is the absolute config path, the rest is the new content.
pub(crate) const WRITE_CONFIG: &str = r#"set -eu
IFS= read -r path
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
/// and deletes the file, so nothing is left on disk after the one read.
pub(crate) const TAKE_CREDENTIALS: &str = r#"set -u
IFS= read -r dir
f="$dir/initial-admin-credentials.txt"
[ -f "$f" ] || exit 0
cat "$f"
rm -f "$f"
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
