use crate::l10n::L10n;
use crate::{config::*, plan::*, scripts::*, serve::Serve, ui::*};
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
    /// `.env` sets `SBM_HOST`, which outranks `[server] host`.
    env_host: bool,
    insecure: bool,
    version: String,
    tailscale: bool,
    init: String,
    me: String,
}

fn t() -> L10n {
    L10n(Lang::from_tag(&host::locale()))
}

fn stored(key: &str) -> String {
    kv::bucket("state")
        .get_string(key)
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn put(key: &str, value: &str) -> Result<(), Error> {
    kv::bucket("state")
        .set_string(key, value)
        .map_err(|e| Error::Internal(format!("{e:?}")))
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

fn env_path(status: &Status) -> String {
    format!("{}/.env", status.dir.trim_end_matches('/'))
}

fn exec(script: &str, stdin: Option<&str>, as_root: bool) -> Result<Output, Error> {
    let input = stdin.map(str::as_bytes);
    let out = match (as_root, input) {
        (true, Some(bytes)) => root::exec_stdin(script, bytes),
        (true, None) => root::exec(script),
        (false, input) => shell::exec(script, input),
    }
    .map_err(|e| Error::Unavailable(format!("{e:?}")))?;
    if out.status == 0 {
        return Ok(out);
    }
    Err(Error::Internal(
        String::from_utf8_lossy(&out.stderr).trim().to_string(),
    ))
}

fn detect() -> Result<Status, Error> {
    let target = stored("target");
    let known = if target.is_empty() { "" } else { "KNOWN=1\n" };
    let script = format!("TARGET={}\n{known}{DETECT}", shq(&target));
    let out = exec(&script, None, false)?;
    let parsed = String::from_utf8_lossy(&out.stdout);
    let mode = field(&parsed, "mode");
    if mode.is_empty() {
        return Err(Error::Unavailable("missing Monitor status".into()));
    }
    Ok(Status {
        mode: mode.to_string(),
        target: field(&parsed, "target").to_string(),
        dir: field(&parsed, "dir").to_string(),
        owner: field(&parsed, "owner").to_string(),
        running: field(&parsed, "running") == "1",
        port: 3770,
        host: ALL.into(),
        env_host: false,
        insecure: false,
        version: field(&parsed, "version").to_string(),
        tailscale: field(&parsed, "tailscale") == "1",
        init: field(&parsed, "init").to_string(),
        me: field(&parsed, "me").to_string(),
    })
}

impl Status {
    // Polls cannot prompt for sudo. Cache only the three panel fields.
    fn load_config(&mut self, poll: bool) -> Result<(), Error> {
        if self.mode == "none" {
            return Ok(());
        }
        let key = format!("config:{}", self.target);
        let text = if poll {
            stored(&key)
        } else {
            let path = format!("{}\n", config_path(self));
            let out = exec(READ_CONFIG, Some(&path), needs_root(&self.target))?;
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let _ = put(&key, &text);
            text
        };
        self.port = field(&text, "port").parse().unwrap_or(3770);
        // .env's SBM_HOST outranks config.toml for the address the monitor
        // binds, so that is the one the panel shows and edits.
        let env_host = field(&text, "env_host");
        self.env_host = !env_host.is_empty();
        self.host = match if self.env_host {
            env_host
        } else {
            field(&text, "host")
        } {
            "" => ALL,
            "localhost" => LOOPBACK,
            host => host,
        }
        .to_string();
        self.insecure = field(&text, "insecure") == "true";
        Ok(())
    }

    fn serve(&self, poll: bool) -> Serve {
        if !self.tailscale || self.mode == "none" {
            return Serve::Off;
        }
        let out = match exec(SERVE_STATUS, None, false) {
            Err(_) if !poll => exec(SERVE_STATUS, None, true),
            result => result,
        };
        match out {
            Ok(out) => Serve::parse(&String::from_utf8_lossy(&out.stdout), self.port),
            Err(_) => Serve::Unknown,
        }
    }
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
        .set(
            "version",
            if status.version.is_empty() {
                t.common().unknown().to_string()
            } else {
                status.version.clone()
            },
        )
        .set(
            "stateLabel",
            match (status.mode.as_str(), status.running) {
                ("none", _) => t.not_installed().to_string(),
                (_, true) => t.common().running().to_string(),
                _ => t.common().stopped().to_string(),
            },
        )
        .set("port", status.port.to_string())
        .set("insecure", status.insecure)
        .set("tailscale", status.tailscale)
}

fn take_initial(status: &Status) -> Option<String> {
    // One attempt per install: a poll may ask for sudo once, not every 5 s.
    let _ = put("pending", "");
    let stdin = format!("{}\n", status.dir);
    exec(TAKE_CREDENTIALS, Some(&stdin), needs_root(&status.target))
        .ok()
        .and_then(|out| parse_initial(&String::from_utf8_lossy(&out.stdout)))
}

fn reset_password(status: &Status, args: &Value, t: &L10n) -> Result<UiActionResult, Error> {
    let draft = Payload(args).str("draftPassword");
    if !draft.is_empty() && draft.len() < 8 {
        return Ok(UiActionResult::new().toast(UiTone::Danger, t.password_too_short()));
    }
    // A blank field asks for one; the panel shows it back so it can be copied.
    let generated = draft.is_empty();
    let password = if generated {
        let out = exec(RANDOM_PASSWORD, None, false)?;
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    } else {
        draft.to_string()
    };
    let run_user = status
        .target
        .strip_prefix("user:")
        .filter(|user| valid_user(user))
        .or_else(|| {
            (status.mode == "openrc" && status.owner != "root" && valid_user(&status.owner))
                .then_some(status.owner.as_str())
        });
    let run = match run_user {
        // The password goes to the child on stdin: in argv it is readable with ps.
        Some(user) => format!(
            "printf '%s\\n' \"$pw\" | runuser -u {} -- sh -c 'IFS= read -r p; export SBM_PW=$p; exec {}'",
            shq(user),
            RESET_CMD
        ),
        None => format!("SBM_PW=\"$pw\" {RESET_CMD}"),
    };
    let script = format!("set -eu\npw=$(cat)\ncd {}\n{run}\n", shq(&status.dir));
    exec(
        &script,
        Some(&format!("{password}\n")),
        needs_root(&status.target),
    )?;
    let result = UiActionResult::new().set("draftPassword", "");
    let result = if generated {
        result.set("initialPassword", password)
    } else {
        result
    };
    Ok(result.toast(UiTone::Success, t.done()).close_sheet())
}

/// `(current user, [other accounts])`: the installer's accounts, minus root.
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
    (
        who,
        lines
            .filter(|name| valid_user(name))
            .map(str::to_string)
            .collect(),
    )
}

fn user_rows(t: &L10n) -> Vec<Value> {
    let (who, users) = list_users();
    let row = |name: &str, title: &str| json!({ "id": name, "name": name, "title": title });
    let me = if who == "root" {
        // Root's own account would install the system service it already offers.
        Vec::new()
    } else if who.is_empty() {
        vec![row("", t.current_account())]
    } else {
        vec![row("", &format!("{} ({who})", t.current_account()))]
    };
    me.into_iter()
        .chain(
            users
                .iter()
                .filter(|name| **name != who)
                .map(|name| row(name, name)),
        )
        .collect()
}

fn run_job(kind: &str, target: &str, purge: bool, t: &L10n) -> Result<String, Error> {
    if !valid_target(target) {
        return Err(Error::InvalidArgument("target".into()));
    }
    let status = detect()?;
    if kind != "install" && (status.mode == "none" || target != status.target) {
        return Err(Error::FailedPrecondition(t.not_installed().into()));
    }
    let plan_host = Host {
        init: &status.init,
        me: &status.me,
        dir: &status.dir,
        owner: &status.owner,
    };
    let (mut script, as_root) = match kind {
        "restart" => restart_script(target),
        _ => install_script(kind, target, &plan_host),
    };
    if kind == "uninstall" && purge {
        // After the installer: it keeps the data directory when it has no
        // terminal to ask on. Removed as the owner, so a symlinked parent
        // cannot aim it outside their home.
        let dir = shq(&status.dir);
        script.push_str(&match status.owner.as_str() {
            owner if as_root && !owner.is_empty() && owner != status.me && valid_user(owner) => {
                format!("runuser -u {} -- rm -rf -- {dir}\n", shq(owner))
            }
            _ => format!("rm -rf -- {dir}\n"),
        });
    }
    let code = if as_root {
        job::run_root(&script)
    } else {
        job::run(&script)
    }?;
    if code != 0 {
        return Err(Error::Internal(format!(
            "{} ({kind}): exit {code}",
            t.common().failed()
        )));
    }
    match kind {
        "install" => {
            put("target", target)?;
            put("pending", "1")?;
            let mut installed = detect()?;
            // Warming the cache; the install already succeeded.
            if installed.mode != "none" {
                let _ = installed.load_config(false);
            }
        }
        "uninstall" => {
            put("target", "")?;
            put("pending", "")?;
            let _ = kv::bucket("state").delete(&format!("config:{target}"));
        }
        _ => {}
    }
    Ok(format!("{kind}: {}", t.done()))
}

fn start_job(kind: &str, target: &str, purge: bool, t: &L10n) -> UiActionResult {
    let title = match kind {
        "install" => t.common().install(),
        "upgrade" => t.upgrade(),
        "restart" => t.restart(),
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

/// After a config edit: show the new state, and ask for the restart it needs.
fn edited(status: &mut Status, t: &L10n) -> Result<UiActionResult, Error> {
    status.load_config(false)?;
    Ok(refresh_result(t, status, &status.serve(false)).toast(UiTone::Info, t.restart_required()))
}

fn manage(action: &str, args: &Value, t: &L10n) -> Result<UiActionResult, Error> {
    let mut status = detect()?;
    if status.mode == "none" && !matches!(action, "sync" | "refresh") {
        return Ok(
            refresh_result(t, &status, &Serve::Off).toast(UiTone::Warning, t.not_installed())
        );
    }
    match action {
        "sync" | "refresh" => {
            let poll = action == "refresh";
            status.load_config(poll)?;
            let result = refresh_result(t, &status, &status.serve(poll));
            // One read per install; after that a poll cannot repeat a sudo prompt.
            if poll && stored("pending") != "1" {
                return Ok(result);
            }
            Ok(match take_initial(&status) {
                Some(password) => result.set("initialPassword", password),
                None => result,
            })
        }
        "start_uninstall" => Ok(start_job(
            "uninstall",
            &status.target,
            Payload(args).bool("purge"),
            t,
        )),
        "upgrade" => Ok(start_job("upgrade", &status.target, false, t)),
        "reset_password" => reset_password(&status, args, t),
        "restart" => Ok(start_job("restart", &status.target, false, t)),
        "set_insecure" => {
            let on = args["insecure"]
                .as_bool()
                .ok_or_else(|| Error::InvalidArgument("insecure".into()))?;
            edit_config(&status, |text| set_insecure(text, on))?;
            edited(&mut status, t)
        }
        "set_host" => {
            let host = Payload(args).str("host");
            if !matches!(host, ALL | LOOPBACK) {
                return Err(Error::InvalidArgument("host".into()));
            }
            status.load_config(false)?;
            if host == ALL {
                let serve = status.serve(false);
                // An unreadable mapping is not evidence of one.
                if matches!(serve, Serve::Monitor { .. } | Serve::Other) {
                    return Ok(refresh_result(t, &status, &serve)
                        .toast(UiTone::Warning, t.close_serve_first()));
                }
            }
            if status.env_host {
                let stdin = format!("{}\n{host}\n", env_path(&status));
                exec(SET_ENV_HOST, Some(&stdin), needs_root(&status.target))?;
            } else {
                edit_config(&status, |text| set_host(text, host))?;
            }
            edited(&mut status, t)
        }
        "serve_on" | "serve_off" => {
            status.load_config(false)?;
            let port = status.port;
            let serve = status.serve(false);
            let script = match (action, &serve) {
                ("serve_on", Serve::Off) if status.host == LOOPBACK && status.tailscale => {
                    format!("tailscale serve --bg --https={port} http://{LOOPBACK}:{port}")
                }
                ("serve_off", Serve::Monitor { .. }) => {
                    format!("tailscale serve --https={port} off")
                }
                _ => {
                    return Ok(refresh_result(t, &status, &serve)
                        .toast(UiTone::Warning, t.common().failed()));
                }
            };
            exec(&script, None, true)?;
            Ok(refresh_result(t, &status, &status.serve(false))
                .close_sheet()
                .toast(UiTone::Success, t.done()))
        }
        _ => Ok(UiActionResult::new()),
    }
}

fn handle(action_id: &str, payload: &str) -> Result<UiActionResult, Error> {
    let t = t();
    let args: Value = serde_json::from_str(payload).unwrap_or_default();
    match action_id {
        "install_picker" => Ok(UiActionResult::new()
            .set("userRows", json!(user_rows(&t)))
            .open_sheet("install_mode")),
        "install_for_user" => {
            let target = match Payload(&args).opt_str("user") {
                // Reserved: an account named "system" keeps its own row.
                Some("@system") => "system".to_string(),
                Some(user) if valid_user(user) => format!("user:{user}"),
                _ => "user".to_string(),
            };
            Ok(start_job("install", &target, false, &t))
        }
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
        serde_json::to_string(&build_card(
            &t,
            &status.mode,
            status.running,
            &status.host,
            status.port,
        ))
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

    fn restart(mode: String) -> Result<String, Error> {
        run_job("restart", &mode, false, &t())
    }
}

bindings::export!(Plugin with_types_in bindings);
