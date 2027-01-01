//! `shy.monitor` — install, upgrade and configure the ServerBox Monitor on the
//! host ServerBox connects to.
//!
//! A *target* names what is managed: `user` (the login account), `user:<name>`
//! (another account, installed through `runuser`) or `system`/`openrc`
//! (`/opt`, root). Long operations run as `sbm:app/jobs` so their output
//! streams; anything outside the login account goes through `sbm:app/root`.

use sbm_plugin_sdk::{
    UiActionSpec, UiActionResult, UiHeaderAction, UiNode, UiSheetSpec, UiSpec, UiTone,
    i18n::{Lang, pick_zh_tw},
};
use serde_json::{Value, json};

const INSTALL_URL: &str =
    "https://raw.githubusercontent.com/lollipopkit/ServerBox/main/monitor/install.sh";

const DETECT: &str = r#"set -u
me=$(id -un)
resolve() {
  case "$1" in
    system) target_out=system; owner=root; mode=system
            unit=/etc/systemd/system/server_box_monitor.service; dir=/opt/server-box-monitor ;;
    openrc) target_out=openrc; owner=root; mode=openrc
            unit=/etc/init.d/server-box-monitor; dir=/opt/server-box-monitor ;;
    user:*) target_out=$1; owner=${1#user:}; mode=user
            home=$(awk -F: -v u="$owner" '$1==u {print $6; exit}' /etc/passwd)
            dir="$home/.local/share/server-box-monitor"
            unit="$home/.config/systemd/user/server_box_monitor.service" ;;
    *) target_out=user; owner=$(id -un); mode=user
       dir="${XDG_DATA_HOME:-$HOME/.local/share}/server-box-monitor"
       unit="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/server_box_monitor.service" ;;
  esac
}
installed_for() {
  case "$mode" in
    openrc) [ -f /etc/init.d/server-box-monitor ] ;;
    *) [ -n "${unit:-}" ] && [ -f "${unit:-}" ] ;;
  esac
}
resolve "${TARGET:-}"
installed_for || resolve ""
installed_for || resolve system
installed_for || resolve openrc
installed_for || mode=none
if [ -n "${unit:-}" ] && [ -f "$unit" ]; then
  if [ "$mode" = openrc ]; then
    w=$(sed -n 's/^directory="\(.*\)"$/\1/p' "$unit" 2>/dev/null | head -n1)
    [ -n "$w" ] && dir=$w
    o=$(sed -n 's/^command_user="\(.*\)"$/\1/p' "$unit" 2>/dev/null | head -n1)
    [ -n "$o" ] && owner=$o
  else
    w=$(sed -n 's/^WorkingDirectory=//p' "$unit" 2>/dev/null | head -n1 | tr -d '\r"')
    [ -n "$w" ] && dir=$w
  fi
fi
running=0
case "$mode" in
  user)
    if [ "$owner" = "$(id -un)" ]; then
      XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-/run/user/$(id -u)} systemctl --user is-active --quiet server_box_monitor.service && running=1
    else
      pgrep -u "$owner" -f server_box_monitor >/dev/null 2>&1 && running=1
    fi ;;
  system) systemctl is-active --quiet server_box_monitor.service && running=1 ;;
  openrc)
    if rc-service server-box-monitor status >/dev/null 2>&1; then
      running=1
    elif pgrep -u "$owner" -f server_box_monitor >/dev/null 2>&1; then
      running=1
    fi ;;
esac
tailscale=0
command -v tailscale >/dev/null 2>&1 && tailscale=1
init=none
if [ -d /run/systemd/system ] && command -v systemctl >/dev/null 2>&1; then init=systemd
elif command -v rc-update >/dev/null 2>&1 && command -v rc-service >/dev/null 2>&1 &&
     command -v openrc-run >/dev/null 2>&1; then init=openrc
fi
printf 'mode=%s\ntarget=%s\ndir=%s\nowner=%s\nrunning=%s\ntailscale=%s\ninit=%s\nme=%s\n' "$mode" "$target_out" "$dir" "$owner" "$running" "$tailscale" "$init" "$me"
"#;

/// First stdin line is the config path; prints the two values the panel shows.
/// Run as the owner of the file, which a poll cannot be.
const READ_CONFIG: &str = r#"set -u
IFS= read -r path
port=3770; insecure=0
if [ -f "$path" ]; then
  p=$(sed -n 's/^port *= *//p' "$path" | head -n1 | tr -d ' \r')
  [ -n "$p" ] && port=$p
  awk '/^\[remote_access\]/{f=1;next} /^\[/{f=0} f && /^[[:space:]]*allow_insecure[[:space:]]*=[[:space:]]*true/{found=1} END{exit found?0:1}' "$path" && insecure=1
fi
printf 'port=%s\ninsecure=%s\n' "$port" "$insecure"
"#;

const USERS: &str = r#"set -u
printf 'WHO\t%s\n' "$(id -un)"
awk -F: '($3==0 || ($3>=1000 && $3<65534)) && $6!="" {print $1}' /etc/passwd
"#;

/// First stdin line is the absolute config path, the rest is the new content.
const WRITE_CONFIG: &str = r#"set -eu
IFS= read -r path
own=; mode=600
if [ -f "$path" ]; then
  own=$(stat -c '%u:%g' "$path" 2>/dev/null || stat -f '%u:%g' "$path")
  mode=$(stat -c '%a' "$path" 2>/dev/null || stat -f '%Lp' "$path")
  cp -p "$path" "$path.serverbox.bak"
fi
t="$path.sbtmp.$$"
cat > "$t"
[ -n "$own" ] && chown "$own" "$t"
chmod "$mode" "$t"
mv -f "$t" "$path"
printf 'OK\n'
"#;

/// First stdin line is the app directory; prints the initial admin credentials
/// once and deletes the file.
const TAKE_CREDENTIALS: &str = r#"set -u
IFS= read -r dir
f="$dir/initial-admin-credentials.txt"
[ -f "$f" ] || exit 0
cat "$f"
rm -f "$f"
"#;

const RESTART_USER: &str = r#"set -eu
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
systemctl --user restart server_box_monitor.service
"#;
const RESTART_SYSTEM: &str = "set -eu\nsystemctl restart server_box_monitor.service\n";
const RESTART_OPENRC: &str = "set -eu\nrc-service server-box-monitor restart\n";

const RANDOM_PASSWORD: &str =
    "set -u\nLC_ALL=C tr -dc 'A-Za-z0-9' </dev/urandom | head -c 24\n";

const RESET_CMD: &str = "./server_box_monitor password --password-env SBM_PW";

// ---------------------------------------------------------------------------
// Strings
// ---------------------------------------------------------------------------

struct T(Lang);

macro_rules! messages {
    ($($name:ident = ($en:literal, $zh:literal)),* $(,)?) => {
        impl T {
            $(
                #[inline]
                fn $name(&self) -> &'static str {
                    self.s($en, $zh)
                }
            )*
        }
    };
}

messages! {
    title = ("Monitor Manager", "Monitor 管理器"),
    install = ("Install", "安装"),
    uninstall = ("Uninstall", "卸载"),
    upgrade = ("Upgrade", "升级"),
    restart = ("Restart", "重启"),
    install_system = ("Install as a system service", "安装为系统服务"),
    install_hint = (
        "Choose the account the Monitor runs as.",
        "选择 Monitor 以哪个账号运行。"
    ),
    mode = ("Mode", "形式"),
    state = ("State", "状态"),
    port = ("Port", "端口"),
    running = ("Running", "运行中"),
    stopped = ("Stopped", "已停止"),
    not_installed = ("Not installed", "未安装"),
    mode_user = ("Per-user service", "用户服务"),
    mode_system = ("System service", "系统服务"),
    mode_openrc = ("OpenRC service", "OpenRC 服务"),
    allow_http = ("Allow plaintext HTTP", "允许明文 HTTP"),
    allow_http_hint = (
        "Only for links that are already encrypted. Allow it for this server in the App too.",
        "仅用于本身已加密的链路；App 里也要为该服务器允许。"
    ),
    password = ("Reset password", "重置密码"),
    password_hint = (
        "Type a new password, or generate one.",
        "输入新密码，或生成一个。"
    ),
    generate = ("Generate", "生成"),
    save = ("Reset", "重置"),
    empty_password = ("Enter or generate a password first", "请先输入或生成密码"),
    password_too_short = ("Password must be at least 8 characters", "密码至少 8 位"),
    done = ("Done", "完成"),
    failed = ("Failed", "失败"),
    refresh = ("Refresh", "刷新"),
    uninstall_hint = (
        "Stops the service and removes the program.",
        "停止服务并删除程序。"
    ),
    purge = ("Also delete its data", "同时删除数据"),
    serve = ("Tailscale HTTPS", "Tailscale HTTPS"),
    serve_hint = (
        "Serves this port over HTTPS in your tailnet. Needs HTTPS certificates; turning it off also frees the port.",
        "通过 Tailscale 给这个端口加上 HTTPS。需要已启用 HTTPS 证书；关闭会清掉这个端口。"
    ),
    serve_on = ("Enable", "开启"),
    serve_off = ("Turn off", "关闭"),
    serve_enabled = ("Enabled", "已开启"),
    serve_disabled = ("Off", "未开启"),
    initial_password = ("Initial password", "初始密码"),
    copy = ("Copy", "复制"),
    copied = ("Copied", "已复制"),
    copy_link = ("Copy tailnet link", "复制 tailnet 链接"),
    dismiss = ("Dismiss", "关闭"),
    current_account = ("This account", "当前账号"),
}

impl T {
    fn s(&self, en: &'static str, zh: &'static str) -> &'static str {
        pick_zh_tw(self.0, en, zh, zh)
    }

    fn mode_label(&self, mode: &str, target: &str) -> String {
        match mode {
            "system" => self.mode_system().into(),
            "openrc" => self.mode_openrc().into(),
            "user" => match target.strip_prefix("user:") {
                Some(name) if !name.is_empty() => format!("{} ({name})", self.mode_user()),
                _ => self.mode_user().into(),
            },
            other => other.into(),
        }
    }
}

// ---------------------------------------------------------------------------
// Declarative UI
// ---------------------------------------------------------------------------

fn build_spec(lang: Lang) -> UiSpec {
    let t = T(lang);

    let info = UiNode::column(
        6.0,
        vec![
            UiNode::kv_bound(t.mode(), "modeLabel", true),
            UiNode::kv_bound(t.state(), "stateLabel", false),
            UiNode::kv_bound(t.port(), "port", true),
        ],
    );

    let initial = UiNode::cond("hasInitial")
        .truthy(true)
        .then(vec![
            UiNode::card(
                Some(t.initial_password()),
                vec![
                    UiNode::text("").text_key("initialPassword").monospace(true).build(),
                    UiNode::row(
                        8.0,
                        vec![
                            UiNode::button("copy_initial", t.copy())
                                .icon("copy")
                                .action(UiActionSpec::copy("{{initialPassword}}"))
                                .build(),
                            UiNode::button("dismiss_initial", t.dismiss())
                                .action(UiActionSpec::remote("dismiss_initial"))
                                .build(),
                        ],
                    ),
                ],
            ),
        ])
        .build();

    let actions = UiNode::cond("installed")
        .truthy(true)
        .then(vec![
            UiNode::row(
                8.0,
                vec![
                    UiNode::button("restart", t.restart())
                        .icon("power")
                        .action(UiActionSpec::remote("restart"))
                        .build(),
                    UiNode::button("upgrade", t.upgrade())
                        .icon("refresh")
                        .action(UiActionSpec::remote("upgrade"))
                        .build(),
                ],
            ),
            UiNode::switch("allow_http", t.allow_http())
                .subtitle(t.allow_http_hint())
                .bind("insecure")
                .action(UiActionSpec::remote("toggle_insecure"))
                .build(),
            UiNode::cond("tailscale")
                .truthy(true)
                .then(vec![
                    UiNode::kv_bound(t.serve(), "serveLabel", false),
                    UiNode::button("serve", t.serve())
                        .icon("network")
                        .action(UiActionSpec::open_sheet("tailscale"))
                        .build(),
                ])
                .build(),
            UiNode::row(
                8.0,
                vec![
                    UiNode::button("password", t.password())
                        .icon("key")
                        .action(UiActionSpec::open_sheet("password"))
                        .build(),
                    UiNode::button("uninstall", t.uninstall())
                        .destructive(true)
                        .icon("delete")
                        .action(UiActionSpec::open_sheet("uninstall"))
                        .build(),
                ],
            ),
        ])
        .otherwise(vec![
            UiNode::button("install", t.install())
                .primary(true)
                .icon("add")
                .action(UiActionSpec::remote("install_picker"))
                .build(),
        ])
        .build();

    UiSpec::new(UiNode::column(12.0, vec![info, initial, actions]))
        .state("installed", json!(false))
        .state("modeLabel", json!(t.not_installed()))
        .state("stateLabel", json!(t.stopped()))
        .state("port", json!("3770"))
        .state("insecure", json!(false))
        .state("tailscale", json!(false))
        .state("serve", json!(false))
        .state("serveLabel", json!(t.serve_disabled()))
        .state("hasInitial", json!(false))
        .state("initialPassword", json!(""))
        .state("userRows", json!([]))
        .state("draftPassword", json!(""))
        .state("purge", json!(false))
        .sheet(
            "install_mode",
            UiSheetSpec::new(
                t.install(),
                UiNode::column(
                    8.0,
                    vec![
                        UiNode::text(t.install_hint()).build(),
                        UiNode::item_list("install_users", "userRows", "id", "title")
                            .row_action(
                                UiActionSpec::remote("install_for_user")
                                    .with_from_row("user", "name"),
                            )
                            .build(),
                        UiNode::button("install_system", t.install_system())
                            .icon("settings_applications")
                            .action(UiActionSpec::remote("install_system"))
                            .build(),
                    ],
                ),
            ),
        )
        .sheet(
            "password",
            UiSheetSpec::new(
                t.password(),
                UiNode::column(
                    10.0,
                    vec![
                        UiNode::text(t.password_hint()).build(),
                        UiNode::input("draft_password")
                            .label(t.password())
                            .bind("draftPassword")
                            .obscure(true)
                            .build(),
                        UiNode::button("generate", t.generate())
                            .icon("refresh")
                            .action(UiActionSpec::remote("generate_password"))
                            .build(),
                    ],
                ),
            )
            .submit(
                t.save(),
                UiActionSpec::remote("reset_password").with_send_keys(["draftPassword"]),
            ),
        )
        .sheet(
            "tailscale",
            UiSheetSpec::new(
                t.serve(),
                UiNode::column(
                    8.0,
                    vec![
                        UiNode::text(t.serve_hint()).build(),
                        UiNode::kv_bound(t.serve(), "serveLabel", false),
                        UiNode::cond("serve")
                            .truthy(true)
                            .then(vec![
                                UiNode::button("serve_off", t.serve_off())
                                    .icon("stop")
                                    .action(UiActionSpec::remote("serve_off"))
                                    .build(),
                            ])
                            .otherwise(vec![
                                UiNode::button("serve_on", t.serve_on())
                                    .icon("shield")
                                    .action(UiActionSpec::remote("serve_on"))
                                    .build(),
                            ])
                            .build(),
                        UiNode::cond("serve")
                            .truthy(true)
                            .then(vec![
                                UiNode::button("copy_serve_url", t.copy_link())
                                    .icon("copy")
                                    .action(UiActionSpec::remote("copy_serve_url"))
                                    .build(),
                            ])
                            .build(),
                    ],
                ),
            ),
        )
        .sheet(
            "uninstall",
            UiSheetSpec::new(
                t.uninstall(),
                UiNode::column(
                    8.0,
                    vec![
                        UiNode::text(t.uninstall_hint()).build(),
                        UiNode::switch("purge", t.purge()).bind("purge").build(),
                        UiNode::button("uninstall_yes", t.uninstall())
                            .destructive(true)
                            .action(
                                UiActionSpec::remote("start_uninstall").with_send_keys(["purge"]),
                            )
                            .build(),
                    ],
                ),
            ),
        )
        .init_action("sync")
        .refresh_action("sync")
        .poll(5000, "refresh")
        .header_action(UiHeaderAction::new(
            "sync",
            t.refresh(),
            "refresh",
            UiActionSpec::remote("sync"),
        ))
}

fn build_card(t: &T, mode: &str, running: bool, port: u16) -> UiNode {
    let body = match mode {
        "none" => t.not_installed().to_string(),
        _ if running => format!("{} · :{port}", t.running()),
        _ => format!("{} · :{port}", t.stopped()),
    };
    UiNode::card(Some(t.title()), vec![UiNode::text(body).build()])
}

// ---------------------------------------------------------------------------
// Config editing (pure, tested)
// ---------------------------------------------------------------------------

/// Sets `[remote_access] allow_insecure` and leaves every other byte alone.
fn set_insecure(text: &str, on: bool) -> String {
    let value = if on { "allow_insecure = true" } else { "allow_insecure = false" };
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();

    match lines.iter().position(|line| line.trim() == "[remote_access]") {
        Some(header) => {
            let end = lines[header + 1..]
                .iter()
                .position(|line| line.trim_start().starts_with('['))
                .map_or(lines.len(), |offset| header + 1 + offset);
            match (header + 1..end).find(|&i| is_allow_insecure(&lines[i])) {
                Some(at) => lines[at] = value.to_string(),
                None => lines.insert(end, value.to_string()),
            }
        }
        None => {
            if lines.last().is_some_and(|line| !line.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push("[remote_access]".to_string());
            lines.push(value.to_string());
        }
    }

    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Whether `[remote_access] allow_insecure` is currently enabled.
fn insecure_enabled(text: &str) -> bool {
    let mut in_section = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_section = line == "[remote_access]";
            continue;
        }
        if !in_section || line.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            if key.trim() == "allow_insecure" {
                return value.split_whitespace().next() == Some("true");
            }
        }
    }
    false
}

/// The file is a short notice with a `password:` line; only that value is
/// shown and copied.
fn parse_initial(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (label, value) = line.split_once(':')?;
        let value = value.trim();
        (label.trim().eq_ignore_ascii_case("password") && !value.is_empty())
            .then(|| value.to_string())
    })
}

fn is_allow_insecure(line: &str) -> bool {
    let line = line.trim_start().trim_start_matches('#').trim();
    line.strip_prefix("allow_insecure")
        .is_some_and(|rest| rest.trim_start().starts_with('='))
}

/// Whether `tailscale serve status --json` exposes HTTPS on [port].
fn serves_port(json: &str, port: u16) -> bool {
    let Ok(status) = serde_json::from_str::<Value>(json) else {
        return false;
    };
    let port = port.to_string();
    status["TCP"][port.as_str()]["HTTPS"]
        .as_bool()
        .unwrap_or(false)
        || status["Web"]
            .as_object()
            .is_some_and(|web| web.keys().any(|host| host.ends_with(&format!(":{port}"))))
}

// ---------------------------------------------------------------------------
// Host layer
// ---------------------------------------------------------------------------

#[cfg(target_arch = "wasm32")]
mod wasm {
    use super::*;
    use bindings::sbm::app::{
        host, job, root, shell, store,
        types::{Error, Output},
    };

    mod bindings {
        wit_bindgen::generate!({
            world: "plugin",
            path: ["wit"],
            generate_all,
        });
    }

    struct Status {
        mode: String,
        target: String,
        dir: String,
        owner: String,
        running: bool,
        port: u16,
        insecure: bool,
        tailscale: bool,
        init: String,
        me: String,
    }

    fn t() -> T {
        T(Lang::from_tag(&host::locale()))
    }

    fn shq(value: &str) -> String {
        format!("'{}'", value.replace('\'', "'\\''"))
    }

    fn valid_user(name: &str) -> bool {
        !name.is_empty()
            && name.len() <= 32
            && !name.starts_with('-')
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    }

    fn stored(key: &str) -> String {
        store::get("state", key)
            .ok()
            .flatten()
            .and_then(|v| String::from_utf8(v).ok())
            .unwrap_or_default()
    }

    fn put(key: &str, value: &str) {
        let _ = store::set("state", key, value.as_bytes(), None);
    }

    fn field<'a>(text: &'a str, key: &str) -> &'a str {
        text.lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .unwrap_or_default()
    }

    fn needs_root(target: &str) -> bool {
        target != "user"
    }

    fn config_path(status: &Status) -> String {
        format!("{}/config.toml", status.dir.trim_end_matches('/'))
    }

    fn exec(script: &str, stdin: Option<&str>, as_root: bool) -> Result<Output, Error> {
        let input = stdin.map(str::as_bytes);
        let out = if as_root {
            match input {
                Some(bytes) => root::exec_stdin(script, bytes),
                None => root::exec(script),
            }
        } else {
            shell::exec(script, input)
        }
        .map_err(|e| Error::Unavailable(format!("{e:?}")))?;
        if out.status != 0 {
            return Err(Error::Internal(
                String::from_utf8_lossy(&out.stderr).trim().to_string(),
            ));
        }
        Ok(out)
    }

    fn detect() -> Status {
        let script = format!("TARGET={}\n{DETECT}", shq(&stored("target")));
        let parsed = shell::exec(&script, None)
            .ok()
            .map(|out| String::from_utf8_lossy(&out.stdout).to_string())
            .unwrap_or_default();
        Status {
            mode: field(&parsed, "mode").to_string(),
            target: field(&parsed, "target").to_string(),
            dir: field(&parsed, "dir").to_string(),
            owner: field(&parsed, "owner").to_string(),
            running: field(&parsed, "running") == "1",
            // Cached, because reading them needs the file owner: see `cache_config`.
            port: stored("port").parse().unwrap_or(3770),
            insecure: stored("insecure") == "1",
            tailscale: field(&parsed, "tailscale") == "1",
            init: field(&parsed, "init").to_string(),
            me: field(&parsed, "me").to_string(),
        }
    }

    fn installed_status() -> Option<Status> {
        let status = detect();
        (status.mode != "none").then_some(status)
    }

    /// Reads port, plaintext-HTTP and Tailscale state as the file owner and
    /// keeps them in the store; the 5s poll repeats them from there.
    fn cache_config() -> Status {
        let mut status = detect();
        if status.mode == "none" {
            return status;
        }
        let stdin = format!("{}\n", config_path(&status));
        if let Ok(out) = exec(READ_CONFIG, Some(&stdin), needs_root(&status.target)) {
            let text = String::from_utf8_lossy(&out.stdout);
            status.port = field(&text, "port").parse().unwrap_or(3770);
            status.insecure = field(&text, "insecure") == "1";
            put("port", &status.port.to_string());
            put("insecure", if status.insecure { "1" } else { "0" });
        }
        let serve = status.tailscale && served(status.port);
        put("serve", if serve { "1" } else { "0" });
        status
    }

    fn served(port: u16) -> bool {
        let script = "tailscale serve status --json";
        let out = match shell::exec(script, None) {
            Ok(out) if out.status == 0 => Ok(out),
            _ => exec(script, None, true),
        };
        out.is_ok_and(|out| {
            serves_port(&String::from_utf8_lossy(&out.stdout), port)
        })
    }

    fn refresh_result(t: &T, status: &Status) -> UiActionResult {
        let serve = status.tailscale && stored("serve") == "1";
        let password = stored("initial");
        UiActionResult::new()
            .set("installed", status.mode != "none")
            .set("modeLabel", t.mode_label(&status.mode, &status.target))
            .set("stateLabel", if status.running { t.running() } else { t.stopped() })
            .set("port", status.port.to_string())
            .set("insecure", status.insecure)
            .set("tailscale", status.tailscale)
            .set("serve", serve)
            .set(
                "serveLabel",
                if serve { t.serve_enabled() } else { t.serve_disabled() },
            )
            .set("hasInitial", !password.is_empty())
            .set("initialPassword", password)
    }

    fn sync(t: &T) -> Result<UiActionResult, Error> {
        Ok(refresh_result(t, &cache_config()))
    }

    fn refresh(t: &T) -> Result<UiActionResult, Error> {
        Ok(refresh_result(t, &detect()))
    }

    fn restart(target: &str) -> Result<(), Error> {
        let script = match target {
            "system" => RESTART_SYSTEM,
            "openrc" => RESTART_OPENRC,
            "user" => RESTART_USER,
            other => {
                let user = shq(other.trim_start_matches("user:"));
                return exec(
                    &format!(
                        "set -eu\nuid=$(id -u {user})\nrunuser -u {user} -- env XDG_RUNTIME_DIR=/run/user/$uid systemctl --user restart server_box_monitor.service\n"
                    ),
                    None,
                    true,
                )
                .map(|_| ());
            }
        };
        exec(script, None, needs_root(target)).map(|_| ())
    }

    /// `tailscale serve` on the monitor port; needs root, so the host asks for
    /// sudo when it is not cached.
    fn set_serve(port: u16, on: bool) -> Result<(), Error> {
        let script = if on {
            format!("tailscale serve --bg --https={port} http://127.0.0.1:{port}")
        } else {
            format!("tailscale serve --https={port} off")
        };
        exec(&script, None, true).map(|_| ())
    }

    /// `https://<machine>.<tailnet>.ts.net:<port>/`, as `tailscale serve` publishes it.
    fn serve_url(port: u16) -> Result<Option<String>, Error> {
        let out = exec("tailscale status --json", None, true)?;
        let status: Value =
            serde_json::from_slice(&out.stdout).map_err(|e| Error::Internal(e.to_string()))?;
        let name = status["Self"]["DNSName"]
            .as_str()
            .unwrap_or_default()
            .trim_end_matches('.');
        Ok((!name.is_empty()).then(|| format!("https://{name}:{port}/")))
    }

    fn toggle_insecure(t: &T) -> Result<UiActionResult, Error> {
        let Some(status) = installed_status() else {
            return Ok(UiActionResult::new().toast(UiTone::Warning, t.not_installed()));
        };
        let as_root = needs_root(&status.target);
        let path = config_path(&status);
        let current = exec(&format!("cat {}", shq(&path)), None, as_root)?;
        let text = String::from_utf8_lossy(&current.stdout).to_string();
        let target_value = !insecure_enabled(&text);
        let new = format!("{path}\n{}", set_insecure(&text, target_value));
        exec(WRITE_CONFIG, Some(&new), as_root)?;
        put("insecure", if target_value { "1" } else { "0" });
        restart(&status.target)?;
        Ok(UiActionResult::new()
            .set("insecure", target_value)
            .toast(UiTone::Success, t.done()))
    }

    fn reset_password(args: &Value, t: &T) -> Result<UiActionResult, Error> {
        let Some(status) = installed_status() else {
            return Ok(UiActionResult::new().toast(UiTone::Warning, t.not_installed()));
        };
        let password = args["draftPassword"].as_str().unwrap_or_default();
        if password.is_empty() {
            return Ok(UiActionResult::new().toast(UiTone::Danger, t.empty_password()));
        }
        if password.len() < 8 {
            return Ok(UiActionResult::new().toast(UiTone::Danger, t.password_too_short()));
        }
        let run_user = status
            .target
            .strip_prefix("user:")
            .filter(|user| valid_user(user))
            .or_else(|| {
                (status.mode == "openrc" && status.owner != "root" && valid_user(&status.owner))
                    .then_some(status.owner.as_str())
            });
        let run = match run_user {
            Some(user) => format!("runuser -u {} -- env SBM_PW=\"$pw\"", shq(user)),
            None => "SBM_PW=\"$pw\"".to_string(),
        };
        let script = format!(
            "set -eu\npw=$(cat)\ncd {}\n{run} {RESET_CMD}\n",
            shq(&status.dir)
        );
        exec(
            &script,
            Some(&format!("{password}\n")),
            needs_root(&status.target),
        )?;
        Ok(UiActionResult::new()
            .set("draftPassword", "")
            .toast(UiTone::Success, t.done())
            .close_sheet())
    }

    /// `(current user, [other accounts])`, same filter as the installer's users.
    fn list_users() -> (String, Vec<String>) {
        let Ok(out) = shell::exec(USERS, None) else {
            return (String::new(), Vec::new());
        };
        let text = String::from_utf8_lossy(&out.stdout);
        let mut lines = text.lines();
        let who = lines
            .next()
            .and_then(|line| line.strip_prefix("WHO\t"))
            .unwrap_or_default()
            .to_string();
        (who, lines.filter(|name| valid_user(name)).map(str::to_string).collect())
    }

    fn user_rows(t: &T) -> Vec<Value> {
        let (who, users) = list_users();
        let me = if who.is_empty() {
            t.current_account().to_string()
        } else {
            format!("{} ({who})", t.current_account())
        };
        let row = |name: &str, title: &str| json!({ "id": name, "name": name, "title": title });
        std::iter::once(row("", &me))
            .chain(users.iter().filter(|name| **name != who).map(|name| row(name, name)))
            .collect()
    }

    /// `(script, runs as root)` for the installer, in the requested target.
    fn install_script(kind: &str, target: &str, status: &Status) -> (String, bool) {
        let head = format!(
            "set -eu\ntmp=$(mktemp)\ntrap 'rm -f \"$tmp\"' EXIT\ncurl -fsSL {} -o \"$tmp\"\n",
            shq(INSTALL_URL)
        );
        let user_target = target
            .strip_prefix("user:")
            .filter(|user| valid_user(user));
        if status.init == "openrc" {
            // OpenRC has only root-owned init scripts; --user picks the run
            // account from SUDO_USER.
            let (system, owner) = match target {
                "system" => (true, ""),
                "user" => (false, status.me.as_str()),
                "openrc" => (
                    status.dir.starts_with("/opt/server-box-monitor"),
                    status.owner.as_str(),
                ),
                _ => (false, user_target.unwrap_or_default()),
            };
            let mut script = head;
            if !system && !owner.is_empty() {
                script.push_str(&format!("SUDO_USER={} ", shq(owner)));
            }
            script.push_str(&format!(
                "sh \"$tmp\" {kind} {}\n",
                if system { "--system" } else { "--user" }
            ));
            return (script, true);
        }
        if let Some(user) = user_target {
            return (
                format!(
                    "{head}home=$(awk -F: -v u={} '$1==u {{print $6; exit}}' /etc/passwd)\n\
                     [ -n \"$home\" ] || {{ echo 'unknown user' >&2; exit 2; }}\n\
                     chmod 644 \"$tmp\"\n\
                     runuser -u {} -- env HOME=\"$home\" XDG_DATA_HOME= XDG_CONFIG_HOME= sh \"$tmp\" {kind} --user\n",
                    shq(user),
                    shq(user)
                ),
                true,
            );
        }
        let flag = if target == "system" { "--system" } else { "--user" };
        (
            format!("{head}sh \"$tmp\" {kind} {flag}\n"),
            target == "system",
        )
    }

    fn capture_initial(target: &str) {
        let Some(dir) = app_dir() else {
            return;
        };
        let stdin = format!("{dir}\n");
        let Ok(out) = exec(TAKE_CREDENTIALS, Some(&stdin), needs_root(target)) else {
            return;
        };
        if let Some(password) = parse_initial(&String::from_utf8_lossy(&out.stdout)) {
            put("initial", &password);
        }
    }

    fn run_job(kind: &str, target: &str, purge: bool, t: &T) -> Result<String, Error> {
        let (script, as_root) = install_script(kind, target, &detect());
        // Detection keys on the unit, which the uninstaller deletes.
        let purge_dir = if kind == "uninstall" && purge { app_dir() } else { None };
        let code = if as_root {
            job::run_root(&script)
        } else {
            job::run(&script)
        }?;
        if code != 0 {
            return Err(Error::Internal(format!("{} ({kind}): exit {code}", t.failed())));
        }
        match kind {
            "install" => {
                put("target", target);
                capture_initial(target);
                cache_config();
            }
            // The installer asks on a TTY before deleting the data directory and
            // keeps it when run from a job, so the removal happens here.
            "uninstall" => {
                if let Some(dir) = purge_dir {
                    let _ = exec(&format!("rm -rf {}", shq(&dir)), None, as_root);
                }
                put("target", "");
                put("serve", "0");
            }
            _ => {}
        }
        Ok(format!("{kind}: {}", t.done()))
    }

    fn app_dir() -> Option<String> {
        installed_status().map(|status| status.dir)
    }

    fn start_job(target: &str, kind: &str, purge: bool, t: &T) -> UiActionResult {
        let title = match kind {
            "install" => t.install(),
            "upgrade" => t.upgrade(),
            _ => t.uninstall(),
        };
        let args = match kind {
            "uninstall" => json!({ "mode": target, "purge": purge }),
            _ => json!({ "mode": target }),
        };
        UiActionResult::new()
            .close_sheet()
            .run_job(kind, Some(args), Some(title.to_string()))
    }

    fn handle(action_id: &str, payload: &str) -> Result<UiActionResult, Error> {
        let t = t();
        let args: Value = serde_json::from_str(payload).unwrap_or_default();
        match action_id {
            "refresh" => refresh(&t),
            "sync" => sync(&t),
            "install_picker" => Ok(UiActionResult::new()
                .set("userRows", json!(user_rows(&t)))
                .open_sheet("install_mode")),
            "install_for_user" => {
                let target = match args["user"].as_str() {
                    Some(user) if valid_user(user) => format!("user:{user}"),
                    _ => "user".to_string(),
                };
                Ok(start_job(&target, "install", false, &t))
            }
            "install_system" => Ok(start_job("system", "install", false, &t)),
            "start_uninstall" => {
                let status = detect();
                let purge = args["purge"].as_bool().unwrap_or(false);
                Ok(start_job(&status.target, "uninstall", purge, &t))
            }
            "upgrade" => Ok(start_job(&detect().target, "upgrade", false, &t)),
            "restart" => {
                restart(&detect().target)?;
                Ok(UiActionResult::new().toast(UiTone::Success, t.done()))
            }
            "copy_serve_url" => {
                let status = cache_config();
                if status.mode == "none" {
                    return Ok(UiActionResult::new().toast(UiTone::Warning, t.not_installed()));
                }
                Ok(match serve_url(status.port)? {
                    Some(url) => UiActionResult::new().copy(url).toast(UiTone::Info, t.copied()),
                    None => UiActionResult::new().toast(UiTone::Danger, t.failed()),
                })
            }
            "toggle_insecure" => toggle_insecure(&t),
            "serve_on" | "serve_off" => {
                let status = cache_config();
                if status.mode == "none" {
                    return Ok(UiActionResult::new().toast(UiTone::Warning, t.not_installed()));
                }
                let on = action_id == "serve_on";
                set_serve(status.port, on)?;
                put("serve", if on { "1" } else { "0" });
                Ok(UiActionResult::new()
                    .set("serve", on)
                    .set(
                        "serveLabel",
                        if on { t.serve_enabled() } else { t.serve_disabled() },
                    )
                    .close_sheet()
                    .toast(UiTone::Success, t.done()))
            }
            "generate_password" => {
                let out = exec(RANDOM_PASSWORD, None, false)?;
                let pw = String::from_utf8_lossy(&out.stdout).trim().to_string();
                Ok(UiActionResult::new()
                    .set("draftPassword", pw)
                    .toast(UiTone::Info, t.generate()))
            }
            "reset_password" => reset_password(&args, &t),
            "dismiss_initial" => {
                let _ = store::delete("state", "initial");
                Ok(UiActionResult::new()
                    .set("hasInitial", false)
                    .set("initialPassword", ""))
            }
            _ => Ok(UiActionResult::new()),
        }
    }

    struct Plugin;

    impl bindings::exports::sbm::app::ui::Guest for Plugin {
        fn spec() -> Result<String, Error> {
            build_spec(t().0)
                .to_json()
                .map_err(|e| Error::Internal(e.to_string()))
        }

        fn action(action_id: String, payload: String) -> Result<String, Error> {
            handle(&action_id, &payload)?
                .to_json()
                .map_err(|e| Error::Internal(e.to_string()))
        }

        fn card() -> Result<String, Error> {
            let t = t();
            let status = detect();
            serde_json::to_string(&build_card(&t, &status.mode, status.running, status.port))
                .map_err(|e| Error::Internal(e.to_string()))
        }
    }

    impl bindings::exports::shy::monitor_manager::jobs::Guest for Plugin {
        fn install(mode: String) -> Result<String, Error> {
            run_job("install", &mode, false, &t())
        }

        fn uninstall(mode: String, purge: bool) -> Result<String, Error> {
            run_job("uninstall", &mode, purge, &t())
        }

        fn upgrade(mode: String) -> Result<String, Error> {
            run_job("upgrade", &mode, false, &t())
        }
    }

    bindings::export!(Plugin with_types_in bindings);
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enables_insecure_in_an_existing_section() {
        let input = "[server]\nport = 3770\n\n[remote_access]\nallow_insecure = false\n";
        let out = set_insecure(input, true);
        assert!(out.contains("allow_insecure = true"));
        assert!(out.contains("[server]\nport = 3770"));
    }

    #[test]
    fn uncomments_the_key_when_it_is_disabled_by_default() {
        let input = "[remote_access]\n# allow_insecure = false\n";
        assert!(set_insecure(input, true).contains("allow_insecure = true"));
        let indented = "[remote_access]\n  # allow_insecure = false\n";
        assert!(set_insecure(indented, true).contains("allow_insecure = true"));
    }

    #[test]
    fn appends_the_key_when_the_section_exists_but_the_key_does_not() {
        let out = set_insecure("[remote_access]\n# something else\n", true);
        assert!(out.contains("# something else\nallow_insecure = true"));
    }

    #[test]
    fn appends_the_section_when_missing() {
        let out = set_insecure("[server]\nport = 3770\n", true);
        assert!(out.contains("[server]\nport = 3770\n\n[remote_access]\nallow_insecure = true\n"));
    }

    #[test]
    fn disabling_writes_false() {
        assert!(set_insecure("[remote_access]\nallow_insecure = true\n", false)
            .contains("allow_insecure = false"));
    }

    #[test]
    fn takes_only_the_password_from_the_credentials_file() {
        let file = "Initial ServerBox Monitor password\npassword: hunter2xyz\nChange the password, then securely delete this file.\n";
        assert_eq!(parse_initial(file).as_deref(), Some("hunter2xyz"));
    }

    #[test]
    fn ignores_files_without_a_password_line() {
        assert_eq!(parse_initial("nothing here\n"), None);
    }

    #[test]
    fn card_reports_state_without_a_host() {
        let t = T(Lang::En);
        assert!(matches!(build_card(&t, "none", false, 3770), UiNode::Card { .. }));
        assert!(matches!(build_card(&t, "user", true, 3770), UiNode::Card { .. }));
    }

    #[test]
    fn reads_insecure_from_the_file() {
        assert!(insecure_enabled("[remote_access]\nallow_insecure = true\n"));
        assert!(!insecure_enabled("[remote_access]\nallow_insecure = false\n"));
        assert!(!insecure_enabled("[remote_access]\n# allow_insecure = true\n"));
        assert!(!insecure_enabled("[other]\nallow_insecure = true\n"));
    }

    #[test]
    fn detects_tailscale_serve_for_the_port() {
        let json = r#"{"TCP":{"3770":{"HTTPS":true}},"Web":{"box.tailnet.ts.net:3770":{"Handlers":{}}}}"#;
        assert!(serves_port(json, 3770));
        assert!(!serves_port(json, 443));
        assert!(!serves_port("{}", 3770));
        assert!(!serves_port("not json", 3770));
        assert!(serves_port(r#"{"Web":{"box.ts.net:443":{}}}"#, 443));
    }
}
