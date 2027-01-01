use crate::l10n::L10n;
use crate::{config::*, scripts::*, serve::Serve, ui::*};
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
    host: String,
    insecure: bool,
    version: String,
    tailscale: bool,
    init: String,
    me: String,
    initial: bool,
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

fn detect() -> Result<Status, Error> {
    // Leftover from versions that cached the installer password.
    let _ = kv::bucket("state").delete("initial");
    let script = format!("TARGET={}\n{DETECT}", shq(&stored("target")));
    let out = exec(&script, None, false)?;
    let parsed = String::from_utf8_lossy(&out.stdout);
    let mode = field(&parsed, "mode");
    if mode.is_empty() { return Err(Error::Unavailable("missing Monitor status".into())); }
    Ok(Status {
        mode: mode.to_string(),
        target: field(&parsed, "target").to_string(),
        dir: field(&parsed, "dir").to_string(),
        owner: field(&parsed, "owner").to_string(),
        running: field(&parsed, "running") == "1",
        port: 3770,
        host: ALL.into(),
        insecure: false,
        version: field(&parsed, "version").to_string(),
        tailscale: field(&parsed, "tailscale") == "1",
        init: field(&parsed, "init").to_string(),
        me: field(&parsed, "me").to_string(),
        initial: field(&parsed, "initial") == "1",
    })
}

impl Status {
    // Polls cannot prompt for sudo. Cache only the three panel fields.
    fn load_config(&mut self, poll: bool) -> Result<(), Error> {
        if self.mode == "none" { return Ok(()); }
        let key = format!("config:{}", self.target);
        let text = if poll {
            stored(&key)
        } else {
            let path = format!("{}\n", config_path(self));
            let out = exec(READ_CONFIG, Some(&path), needs_root(&self.target))?;
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            put(&key, &text);
            text
        };
        self.port = field(&text, "port").parse().unwrap_or(3770);
        self.host = match field(&text, "host") {
            "" => ALL,
            "localhost" => LOOPBACK,
            host => host,
        }.to_string();
        self.insecure = field(&text, "insecure") == "true";
        Ok(())
    }

    fn serve(&self, poll: bool) -> Serve {
        if !self.tailscale || self.mode == "none" { return Serve::Off; }
        let script = format!("port={}\n{SERVE_STATUS}", self.port);
        let out = match exec(&script, None, false) {
            Err(_) if !poll => exec(&script, None, true),
            result => result,
        };
        match out {
            Ok(out) => Serve::parse(&String::from_utf8_lossy(&out.stdout), self.port, self.running),
            Err(_) => Serve::Unknown,
        }
    }
}

fn mode_label(t: &L10n, mode: &str, target: &str) -> String {
    match mode {
        "none" => t.not_installed().into(),
        "system" => t.mode_system().into(),
        "openrc" => t.mode_openrc().into(),
        "user" => match target.strip_prefix("user:") {
            Some(name) if !name.is_empty() => format!("{} ({name})", t.mode_user()),
            _ => t.mode_user().into(),
        },
        other => other.into(),
    }
}

fn refresh_result(t: &L10n, status: &Status, serve: &Serve) -> UiActionResult {
    serve_controls(t, &status.host, serve)
        .set("installed", status.mode != "none")
        .set("modeLabel", mode_label(t, &status.mode, &status.target))
        .set("version", if status.version.is_empty() {
            t.common().unknown().to_string()
        } else {
            status.version.clone()
        })
        .set("stateLabel", if status.running { t.common().running() } else { t.common().stopped() })
        .set("port", status.port.to_string())
        .set("insecure", status.insecure)
        .set("tailscale", status.tailscale)
}

fn take_initial(status: &Status) -> Option<String> {
    if !status.initial { return None; }
    let stdin = format!("{}\n", status.dir);
    exec(TAKE_CREDENTIALS, Some(&stdin), needs_root(&status.target))
        .ok()
        .and_then(|out| parse_initial(&String::from_utf8_lossy(&out.stdout)))
}

fn edit_config(status: &Status, edit: impl FnOnce(&str) -> String) -> Result<(), Error> {
    let as_root = needs_root(&status.target);
    let path = config_path(status);
    let out = exec(&format!("cat {}", shq(&path)), None, as_root)?;
    let text = String::from_utf8(out.stdout).map_err(|e| Error::Internal(e.to_string()))?;
    let new = edit(&text);
    if new == text {
        return Ok(());
    }
    exec(WRITE_CONFIG, Some(&format!("{path}\n{new}")), as_root).map(|_| ())
}

fn restart(status: &Status) -> Result<(), Error> {
    let target = status.target.as_str();
    let script = match target {
        "system" => RESTART_SYSTEM.to_string(),
        "openrc" => RESTART_OPENRC.to_string(),
        "user" => RESTART_USER.to_string(),
        other => {
            let user = other.trim_start_matches("user:");
            if !valid_user(user) {
                return Err(Error::FailedPrecondition("invalid user".into()));
            }
            let q = shq(user);
            format!(
                "uid=$(id -u {q})\nrunuser -u {q} -- env XDG_RUNTIME_DIR=/run/user/$uid systemctl --user restart server_box_monitor.service"
            )
        }
    };
    exec(&script, None, needs_root(target)).map(|_| ())
}

fn reset_password(status: &Status, args: &Value, t: &L10n) -> Result<UiActionResult, Error> {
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

fn system_rows(t: &L10n) -> Vec<Value> {
    vec![json!({ "id": "system", "name": "system", "title": t.install_system() })]
}

/// `uninstall` asks the terminal before deleting the data directory. A job has
/// no terminal to answer, so give it none: it then keeps the directory, and
/// the plugin removes it itself when asked to purge.
fn installer_run(kind: &str, run: &str) -> String {
    if kind == "uninstall" {
        format!("if command -v setsid >/dev/null 2>&1; then setsid -w {run} </dev/null; else {run} </dev/null; fi")
    } else {
        run.to_string()
    }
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
        let flag = if system { "--system" } else { "--user" };
        script.push_str(&installer_run(kind, &format!("sh \"$tmp\" {kind} {flag}")));
        script.push('\n');
        return (script, true);
    }
    if let Some(user) = user_target {
        return (
            format!(
                "{head}home=$(awk -F: -v u={} '$1==u {{print $6; exit}}' /etc/passwd)\n\
                 [ -n \"$home\" ] || {{ echo 'unknown user' >&2; exit 2; }}\n\
                 chmod 644 \"$tmp\"\n\
                 {}\n",
                shq(user),
                installer_run(
                    kind,
                    &format!("runuser -u {} -- env HOME=\"$home\" XDG_DATA_HOME= XDG_CONFIG_HOME= sh \"$tmp\" {kind} --user", shq(user))
                )
            ),
            true,
        );
    }
    let flag = if target == "system" { "--system" } else { "--user" };
    let run = installer_run(kind, &format!("sh \"$tmp\" {kind} {flag}"));
    (format!("{head}{run}\n"), target == "system")
}

fn run_job(kind: &str, target: &str, purge: bool, t: &L10n) -> Result<String, Error> {
    let status = detect()?;
    if kind != "install" && (status.mode == "none" || target != status.target) {
        return Err(Error::FailedPrecondition(t.not_installed().into()));
    }
    let (mut script, as_root) = install_script(kind, target, &status);
    if kind == "uninstall" && purge {
        // After the installer: it keeps the data directory when it has no
        // terminal to ask on, so the removal belongs here.
        script.push_str(&format!("rm -rf -- {}\n", shq(&status.dir)));
    }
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
            let mut installed = detect()?;
            if installed.mode != "none" {
                installed.load_config(false)?;
            }
        }
        "uninstall" => {
            put("target", "");
            let _ = kv::bucket("state").delete(&format!("config:{target}"));
        }
        _ => {}
    }
    Ok(format!("{kind}: {}", t.done()))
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
        // Whatever the card held belongs to the install being replaced.
        .set("hasInitial", false)
        .set("initialPassword", "")
        .run_job(kind, Some(args), Some(title.to_string()))
}

fn manage(action: &str, args: &Value, t: &L10n) -> Result<UiActionResult, Error> {
    let mut status = detect()?;
    if status.mode == "none" && !matches!(action, "sync" | "refresh") {
        return Ok(refresh_result(t, &status, &Serve::Off).toast(UiTone::Warning, t.not_installed()));
    }
    match action {
        "sync" | "refresh" => {
            let poll = action == "refresh";
            status.load_config(poll)?;
            let result = refresh_result(t, &status, &status.serve(poll));
            // Read and delete in one step; the file never outlives the read.
            return Ok(match take_initial(&status) {
                Some(password) => result.set("hasInitial", true).set("initialPassword", password),
                None => result,
            });
        }
        "start_uninstall" => return Ok(start_job(&status.target, "uninstall", Payload(args).bool("purge"), t)),
        "upgrade" => return Ok(start_job(&status.target, "upgrade", false, t)),
        "reset_password" => return reset_password(&status, args, t),
        "restart" => {
            restart(&status)?;
            return Ok(UiActionResult::new().toast(UiTone::Success, t.done()));
        }
        "set_insecure" => {
            let on = args["insecure"].as_bool().ok_or_else(|| Error::InvalidArgument("insecure".into()))?;
            edit_config(&status, |text| set_insecure(text, on))?;
        }
        "set_host" => {
            let host = Payload(args).str("host");
            if !matches!(host, ALL | LOOPBACK) {
                return Err(Error::InvalidArgument("host".into()));
            }
            if host == ALL {
                status.load_config(false)?;
                let serve = status.serve(false);
                if serve != Serve::Off {
                    return Ok(refresh_result(t, &status, &serve).toast(UiTone::Warning, t.close_serve_first()));
                }
            }
            edit_config(&status, |text| set_host(text, host))?;
        }
        "serve_on" | "serve_off" => {
            status.load_config(false)?;
            let port = status.port;
            let serve = status.serve(false);
            let script = match (action, &serve) {
                ("serve_on", Serve::Off) if status.host == LOOPBACK && status.tailscale =>
                    format!("tailscale serve --bg --https={port} http://{LOOPBACK}:{port}"),
                ("serve_off", Serve::Monitor { .. }) => format!("tailscale serve --https={port} off"),
                _ => return Ok(refresh_result(t, &status, &serve).toast(UiTone::Warning, t.common().failed())),
            };
            exec(&script, None, true)?;
            return Ok(refresh_result(t, &status, &status.serve(false)).close_sheet().toast(UiTone::Success, t.done()));
        }
        _ => return Ok(UiActionResult::new()),
    }
    status.load_config(false)?;
    Ok(refresh_result(t, &status, &status.serve(false)).toast(UiTone::Info, t.restart_required()))
}

fn handle(action_id: &str, payload: &str) -> Result<UiActionResult, Error> {
    let t = t();
    let args: Value = serde_json::from_str(payload).unwrap_or_default();
    match action_id {
        "install_picker" => Ok(UiActionResult::new()
            .set("systemRows", json!(system_rows(&t)))
            .set("userRows", json!(user_rows(&t)))
            .open_sheet("install_mode")),
        "install_for_user" => {
            let target = match Payload(&args).opt_str("user") {
                Some("system") => "system".to_string(),
                Some(user) if valid_user(user) => format!("user:{user}"),
                _ => "user".to_string(),
            };
            Ok(start_job(&target, "install", false, &t))
        }
        "generate_password" => {
            let out = exec(RANDOM_PASSWORD, None, false)?;
            let pw = String::from_utf8_lossy(&out.stdout).trim().to_string();
            Ok(UiActionResult::new()
                .set("draftPassword", pw)
                .toast(UiTone::Info, t.generate()))
        }
        "dismiss_initial" => Ok(UiActionResult::new()
            .set("hasInitial", false)
            .set("initialPassword", "")),
        _ => manage(action_id, &args, &t),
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
        let mut status = detect()?;
        status.load_config(true)?;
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

#[cfg(test)]
mod tests {
    #[test]
    fn uninstall_never_gets_a_terminal_to_wait_on() {
        let run = super::installer_run("uninstall", "sh \"$tmp\" uninstall --system");
        assert!(run.contains("setsid -w") && run.contains("</dev/null"), "{run}");
        assert_eq!(super::installer_run("install", "sh x"), "sh x");
    }
}
