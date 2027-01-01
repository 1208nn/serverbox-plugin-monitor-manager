use crate::l10n::L10n;
use crate::{config::*, scripts::*, ui::*};
use bindings::sbm::app::{
    host, job, root, shell,
    types::{Error, Output},
};
use sbm_plugin_sdk::{Payload, UiActionResult, UiTone, i18n::Lang, shell::quote_unix as shq};
use serde_json::{Value, json};

mod bindings {
    wit_bindgen::generate!({
        world: "plugin",
        path: ["wit"],
        generate_all,
    });
}

sbm_plugin_sdk::define_store!(mod kv, super::bindings::sbm::app::store, super::bindings::sbm::app::types::Error);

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

fn t() -> L10n {
    L10n(Lang::from_tag(&host::locale()))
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
    kv::bucket("state").get_string(key).ok().flatten().unwrap_or_default()
}

fn put(key: &str, value: &str) {
    let _ = kv::bucket("state").set_string(key, value);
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

fn mode_label(t: &L10n, mode: &str, target: &str) -> String {
    match mode {
        "system" => t.mode_system().into(),
        "openrc" => t.mode_openrc().into(),
        "user" => match target.strip_prefix("user:") {
            Some(name) if !name.is_empty() => format!("{} ({name})", t.mode_user()),
            _ => t.mode_user().into(),
        },
        other => other.into(),
    }
}

fn refresh_result(t: &L10n, status: &Status) -> UiActionResult {
    let serve = status.tailscale && stored("serve") == "1";
    let password = stored("initial");
    UiActionResult::new()
        .set("installed", status.mode != "none")
        .set("modeLabel", mode_label(t, &status.mode, &status.target))
        .set("stateLabel", if status.running { t.common().running() } else { t.common().stopped() })
        .set("port", status.port.to_string())
        .set("insecure", status.insecure)
        .set("tailscale", status.tailscale)
        .set("serve", serve)
        .set(
            "serveLabel",
            if serve { t.common().enabled() } else { t.serve_disabled() },
        )
        .set("hasInitial", !password.is_empty())
        .set("initialPassword", password)
}

fn sync(t: &L10n) -> Result<UiActionResult, Error> {
    Ok(refresh_result(t, &cache_config()))
}

fn refresh(t: &L10n) -> Result<UiActionResult, Error> {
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

fn toggle_insecure(t: &L10n) -> Result<UiActionResult, Error> {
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

fn reset_password(args: &Value, t: &L10n) -> Result<UiActionResult, Error> {
    let Some(status) = installed_status() else {
        return Ok(UiActionResult::new().toast(UiTone::Warning, t.not_installed()));
    };
    let password = Payload(args).str("draftPassword");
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

fn user_rows(t: &L10n) -> Vec<Value> {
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

fn run_job(kind: &str, target: &str, purge: bool, t: &L10n) -> Result<String, Error> {
    let (script, as_root) = install_script(kind, target, &detect());
    // Detection keys on the unit, which the uninstaller deletes.
    let purge_dir = if kind == "uninstall" && purge { app_dir() } else { None };
    let code = if as_root {
        job::run_root(&script)
    } else {
        job::run(&script)
    }?;
    if code != 0 {
        return Err(Error::Internal(format!("{} ({kind}): exit {code}", t.common().failed())));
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

fn start_job(target: &str, kind: &str, purge: bool, t: &L10n) -> UiActionResult {
    let title = match kind {
        "install" => t.common().install(),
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
            let target = match Payload(&args).opt_str("user") {
                Some(user) if valid_user(user) => format!("user:{user}"),
                _ => "user".to_string(),
            };
            Ok(start_job(&target, "install", false, &t))
        }
        "install_system" => Ok(start_job("system", "install", false, &t)),
        "start_uninstall" => {
            let status = detect();
            let purge = Payload(&args).bool("purge");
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
                None => UiActionResult::new().toast(UiTone::Danger, t.common().failed()),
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
                    if on { t.common().enabled() } else { t.serve_disabled() },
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
            let _ = kv::bucket("state").delete("initial");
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
