/// `user:<name>` paths come from /etc/passwd, never from that account's own
/// writable unit; KNOWN (the host recorded an install there) keeps a 700 home
/// from reading as "not installed".
///
/// shortcut: that account's XDG_DATA_HOME is not honoured.
pub(crate) const DETECT: &str = include_str!("detect.sh");

/// Only return panel fields; config.toml can also contain secrets. `.env`
/// outranks config.toml for the listen address (`SBM_HOST`), so it is read
/// here too and the panel shows what the monitor actually binds.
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
envf=${path%/*}/.env
if [ -f "$envf" ]; then
  sed -n 's/^SBM_HOST=//p' "$envf" | tail -n 1 | tr -d '\042\047' | sed 's|^|env_host=|'
fi
"#;

/// Rewrites `SBM_HOST` in a `.env`, keeping the file's owner and mode.
pub(crate) const SET_ENV_HOST: &str = r#"set -eu
IFS= read -r path
IFS= read -r host
[ -f "$path" ] || exit 0
own=$(stat -c '%u:%g' "$path" 2>/dev/null || stat -f '%u:%g' "$path")
mode=$(stat -c '%a' "$path" 2>/dev/null || stat -f '%Lp' "$path")
t=$(mktemp "$path.sbtmp.XXXXXX")
trap 'rm -f "$t"' EXIT
sed "s|^SBM_HOST=.*|SBM_HOST=$host|" "$path" > "$t"
[ "$(id -u)" -eq 0 ] && chown "$own" "$t"
chmod "$mode" "$t"
mv -f "$t" "$path"
printf 'OK\n'
"#;

pub(crate) const SERVE_STATUS: &str = "tailscale serve status --json";

pub(crate) const USERS: &str = r#"set -u
printf 'WHO\t%s\n' "$(id -un)"
awk -F: '$3>=1000 && $3<65534 && $6!="" {print $1}' /etc/passwd
"#;

/// First stdin line is the absolute config path, the rest is the new content.
pub(crate) const WRITE_CONFIG: &str = r#"set -eu
IFS= read -r path
# A symlinked config belongs to whatever manages it: replace its target, not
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
/// and deletes the file, but only once a password line came out of it.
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

pub(crate) const RANDOM_PASSWORD: &str =
    "set -u\nLC_ALL=C tr -dc 'A-Za-z0-9' </dev/urandom | head -c 24\n";

pub(crate) const RESET_CMD: &str = "./server_box_monitor password --password-env SBM_PW";
