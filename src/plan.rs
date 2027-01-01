//! Which installer invocation a target gets. Free of host bindings (and so of
//! the wasm-only gate), it is testable on the build machine.

use sbm_plugin_sdk::shell::quote_unix as shq;

pub(crate) const INSTALL_URL: &str =
    "https://raw.githubusercontent.com/lollipopkit/ServerBox/main/monitor/install.sh";

/// The parts of a detected status an install depends on.
pub(crate) struct Host<'a> {
    pub init: &'a str,
    pub me: &'a str,
    pub dir: &'a str,
    pub owner: &'a str,
}

pub(crate) fn valid_user(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// `user`, `user:<name>`, `system` or `openrc`.
pub(crate) fn valid_target(target: &str) -> bool {
    matches!(target, "user" | "system" | "openrc")
        || target.strip_prefix("user:").is_some_and(valid_user)
}

/// `uninstall` asks the terminal before deleting the data directory. A job has
/// no terminal to answer, so give it none: it then keeps the directory, and
/// the plugin removes it itself when asked to purge.
pub(crate) fn installer_run(kind: &str, run: &str) -> String {
    if kind == "uninstall" {
        format!(
            "if command -v setsid >/dev/null 2>&1; then setsid -w {run} </dev/null; else {run} </dev/null; fi"
        )
    } else {
        run.to_string()
    }
}

/// `(script, runs as root)` for the installer, in the requested target.
pub(crate) fn install_script(kind: &str, target: &str, host: &Host) -> (String, bool) {
    let head = format!(
        "set -eu\ntmp=$(mktemp)\ntrap 'rm -f \"$tmp\"' EXIT\ncurl -fsSL {} -o \"$tmp\"\n",
        shq(INSTALL_URL)
    );
    let cmd = format!("sh \"$tmp\" {kind}");
    let user = target.strip_prefix("user:").filter(|user| valid_user(user));
    let (as_root, setup, run) = if host.init == "openrc" {
        // OpenRC has only root-owned init scripts; --user picks the run
        // account from SUDO_USER.
        let (system, owner) = match target {
            "system" => (true, ""),
            "user" => (false, host.me),
            "openrc" => (host.dir.starts_with("/opt/server-box-monitor"), host.owner),
            _ => (false, user.unwrap_or_default()),
        };
        let setup = if !system && !owner.is_empty() {
            format!("SUDO_USER={} ", shq(owner))
        } else {
            String::new()
        };
        let run = format!("{cmd} {}", if system { "--system" } else { "--user" });
        (true, setup, run)
    } else if let Some(user) = user {
        let setup = format!(
            "home=$(awk -F: -v u={} '$1==u {{print $6; exit}}' /etc/passwd)\n\
             [ -n \"$home\" ] || {{ echo 'unknown user' >&2; exit 2; }}\n\
             chmod 644 \"$tmp\"\n",
            shq(user)
        );
        let run = format!(
            "runuser -u {} -- env HOME=\"$home\" XDG_DATA_HOME= XDG_CONFIG_HOME= {cmd} --user",
            shq(user)
        );
        (true, setup, run)
    } else if target == "system" {
        (true, String::new(), format!("{cmd} --system"))
    } else {
        (false, String::new(), format!("{cmd} --user"))
    };
    (
        format!("{head}{setup}{}\n", installer_run(kind, &run)),
        as_root,
    )
}

pub(crate) const RESTART_USER: &str = r#"set -eu
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
systemctl --user restart --no-block server_box_monitor.service
"#;
pub(crate) const RESTART_SYSTEM: &str =
    "set -eu\nsystemctl restart --no-block server_box_monitor.service\n";
pub(crate) const RESTART_OPENRC: &str = "set -eu\nrc-service server-box-monitor restart\n";

/// `(script, runs as root)` for restarting the installed unit. The command
/// returns once the job is queued, so the button never waits on the service.
pub(crate) fn restart_script(target: &str) -> (String, bool) {
    match target {
        "system" => (RESTART_SYSTEM.into(), true),
        "openrc" => (RESTART_OPENRC.into(), true),
        "user" => (RESTART_USER.into(), false),
        user => {
            let q = shq(user.trim_start_matches("user:"));
            (
                format!(
                    "uid=$(id -u {q})\nrunuser -u {q} -- env XDG_RUNTIME_DIR=/run/user/$uid systemctl --user restart --no-block server_box_monitor.service\n"
                ),
                true,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host<'a>(init: &'a str, me: &'a str, dir: &'a str, owner: &'a str) -> Host<'a> {
        Host {
            init,
            me,
            dir,
            owner,
        }
    }

    #[test]
    fn uninstall_never_gets_a_terminal_to_wait_on() {
        let run = installer_run("uninstall", "sh \"$tmp\" uninstall --system");
        assert!(
            run.contains("setsid -w") && run.contains("</dev/null"),
            "{run}"
        );
        assert_eq!(installer_run("install", "sh x"), "sh x");
    }

    #[test]
    fn targets_map_to_the_right_installer_form() {
        let bob_dir = "/home/bob/.local/share/server-box-monitor";
        let alice_dir = "/home/alice/.local/share/server-box-monitor";
        let cases = [
            (
                host("systemd", "bob", bob_dir, "bob"),
                "user",
                false,
                "sh \"$tmp\" install --user",
                "runuser",
            ),
            (
                host("systemd", "bob", "/opt/server-box-monitor", "root"),
                "system",
                true,
                "sh \"$tmp\" install --system",
                "runuser",
            ),
            (
                host("systemd", "bob", alice_dir, "alice"),
                "user:alice",
                true,
                "runuser -u 'alice' -- env HOME=\"$home\" XDG_DATA_HOME= XDG_CONFIG_HOME=",
                "--system",
            ),
            (
                host("openrc", "bob", bob_dir, "bob"),
                "user",
                true,
                "SUDO_USER='bob' sh \"$tmp\" install --user",
                "--system",
            ),
            (
                host("openrc", "bob", "/opt/server-box-monitor", "root"),
                "system",
                true,
                "sh \"$tmp\" install --system",
                "SUDO_USER",
            ),
            (
                host("openrc", "bob", alice_dir, "alice"),
                "user:alice",
                true,
                "SUDO_USER='alice' sh \"$tmp\" install --user",
                "--system",
            ),
        ];
        for (host, target, as_root, want, unwanted) in cases {
            let (script, root) = install_script("install", target, &host);
            assert_eq!(root, as_root, "{target}: {script}");
            assert!(script.contains(want), "{target}: {script}");
            assert!(!script.contains(unwanted), "{target}: {script}");
        }
    }

    #[test]
    fn restart_queues_the_job_and_asks_for_root_only_outside_the_login_account() {
        for target in ["user", "system", "openrc", "user:alice"] {
            let (script, as_root) = restart_script(target);
            assert_eq!(as_root, target != "user", "{target}: {script}");
            assert_eq!(
                script.contains("--no-block"),
                target != "openrc",
                "{target}: {script}"
            );
        }
        assert!(
            restart_script("user:alice")
                .0
                .contains("runuser -u 'alice'")
        );
    }

    #[test]
    fn targets_outside_the_known_forms_are_rejected() {
        assert!(valid_target("user") && valid_target("system") && valid_target("user:alice"));
        assert!(
            !valid_target("user:") && !valid_target("user:bad/name") && !valid_target("@system")
        );
    }
}
