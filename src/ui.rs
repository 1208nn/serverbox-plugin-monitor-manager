use crate::{
    config::{ALL, LOOPBACK},
    l10n::L10n,
    serve::Serve,
};
use sbm_plugin_sdk::{
    UiActionResult, UiActionSpec, UiHeaderAction, UiNode, UiOption, UiSheetSpec, UiSpec, UiTone,
    i18n::Lang,
};
use serde_json::json;

fn btn(id: &str, label: &str, icon: &str, action: UiActionSpec) -> UiNode {
    UiNode::button(id, label).icon(icon).action(action).build()
}
fn rbtn(id: &str, label: &str, icon: &str) -> UiNode {
    btn(id, label, icon, UiActionSpec::remote(id))
}
fn sbtn(id: &str, label: &str, icon: &str, sheet: &str) -> UiNode {
    btn(id, label, icon, UiActionSpec::open_sheet(sheet))
}
fn cond(key: &str, then: Vec<UiNode>, otherwise: Vec<UiNode>) -> UiNode {
    UiNode::cond(key)
        .truthy(true)
        .then(then)
        .otherwise(otherwise)
        .build()
}
fn when(key: &str, children: Vec<UiNode>) -> UiNode {
    cond(key, children, Vec::new())
}
fn sheet(title: &str, spacing: f32, children: Vec<UiNode>) -> UiSheetSpec {
    UiSheetSpec::new(title, UiNode::column(spacing, children))
}

pub(crate) fn serve_controls(t: &L10n, host: &str, serve: &Serve) -> UiActionResult {
    let (label, url) = match serve {
        Serve::Off => (t.serve_disabled().to_string(), ""),
        Serve::Unknown => (t.common().unknown().to_string(), ""),
        Serve::Other => (t.port_in_use().to_string(), ""),
        Serve::Monitor { url } => (t.common().enabled().to_string(), url.as_str()),
    };
    UiActionResult::new()
        .set("host", host)
        .set("serve", !url.is_empty())
        .set("serveWarn", matches!(serve, Serve::Unknown | Serve::Other))
        .set("serveUrl", url)
        .set("serveLabel", label)
        .set("serveBlocked", host != LOOPBACK || *serve != Serve::Off)
}

pub(crate) fn build_spec(lang: Lang) -> UiSpec {
    let t = L10n(lang);
    let info = UiNode::column(
        6.0,
        vec![
            UiNode::kv_bound(t.common().state(), "stateLabel", true),
            when(
                "installed",
                vec![
                    UiNode::kv_bound(t.mode(), "modeLabel", true),
                    UiNode::kv_bound(t.version(), "version", true),
                    UiNode::kv_bound(t.port(), "port", true),
                ],
            ),
        ],
    );
    let initial = when(
        "initialPassword",
        vec![UiNode::card(
            Some(t.new_password()),
            vec![
                UiNode::text("")
                    .text_key("initialPassword")
                    .monospace(true)
                    .build(),
                UiNode::row(
                    8.0,
                    vec![
                        btn(
                            "copy_initial",
                            t.copy(),
                            "copy",
                            UiActionSpec::copy("{{initialPassword}}"),
                        ),
                        btn(
                            "dismiss_initial",
                            t.dismiss(),
                            "close",
                            UiActionSpec::set("initialPassword", ""),
                        ),
                    ],
                ),
            ],
        )],
    );
    let serve_toggle = cond(
        "serve",
        vec![rbtn("serve_off", t.serve_off(), "stop")],
        vec![
            UiNode::button("serve_on", t.common().enable())
                .icon("shield")
                .disabled_key("serveBlocked")
                .action(UiActionSpec::remote("serve_on"))
                .build(),
        ],
    );
    let serve_entry = |tone: UiTone| {
        UiNode::banner(t.serve())
            .icon("network")
            .title_key("serveLabel")
            .tone(tone)
            .action(UiActionSpec::open_sheet("tailscale"))
            .build()
    };
    let serve_banner = cond(
        "serve",
        vec![serve_entry(UiTone::Success)],
        vec![cond(
            "serveWarn",
            vec![serve_entry(UiTone::Warning)],
            vec![serve_entry(UiTone::Neutral)],
        )],
    );
    let actions = cond(
        "installed",
        vec![
            UiNode::row(
                8.0,
                vec![
                    rbtn("restart", t.restart(), "power"),
                    rbtn("upgrade", t.upgrade(), "refresh"),
                    sbtn("password", t.password(), "key", "password"),
                    UiNode::button("uninstall", t.uninstall())
                        .destructive(true)
                        .icon("delete")
                        .action(UiActionSpec::open_sheet("uninstall"))
                        .build(),
                ],
            ),
            UiNode::switch("allow_http", t.allow_http())
                .bind("insecure")
                .action(UiActionSpec::remote("set_insecure").with_send_keys(["insecure"]))
                .build(),
            UiNode::select(
                "listen",
                vec![UiOption::new(ALL, ALL), UiOption::new(LOOPBACK, LOOPBACK)],
            )
            .label(t.listen())
            .bind("host")
            .action(UiActionSpec::remote("set_host").with_send_keys(["host"]))
            .build(),
            when("tailscale", vec![serve_banner]),
        ],
        vec![
            UiNode::button("install", t.common().install())
                .primary(true)
                .icon("add")
                .action(UiActionSpec::remote("install_picker"))
                .build(),
        ],
    );

    UiSpec::new(UiNode::column(12.0, vec![info, initial, actions]))
        .state("installed", json!(false))
        .state("modeLabel", json!(t.not_installed()))
        .state("version", json!(t.common().unknown()))
        .state("stateLabel", json!(t.not_installed()))
        .state("port", json!("3770"))
        .state("host", json!(ALL))
        .state("insecure", json!(false))
        .state("tailscale", json!(false))
        .state("serve", json!(false))
        .state("serveWarn", json!(false))
        .state("serveBlocked", json!(true))
        .state("serveUrl", json!(""))
        .state("serveLabel", json!(t.serve_disabled()))
        .state("initialPassword", json!(""))
        .state(
            "systemRows",
            json!([{ "id": "@system", "name": "@system", "title": t.install_system() }]),
        )
        .state("userRows", json!([]))
        .state("draftPassword", json!(""))
        .state("purge", json!(false))
        .sheet(
            "install_mode",
            sheet(
                t.common().install(),
                8.0,
                vec![
                    UiNode::item_list("install_system", "systemRows", "id", "title")
                        .row_action(
                            UiActionSpec::remote("install_for_user").with_from_row("user", "name"),
                        )
                        .build(),
                    UiNode::item_list("install_users", "userRows", "id", "title")
                        .row_action(
                            UiActionSpec::remote("install_for_user").with_from_row("user", "name"),
                        )
                        .build(),
                ],
            ),
        )
        .sheet(
            "password",
            sheet(
                t.password(),
                10.0,
                vec![
                    UiNode::text(t.password_hint()).build(),
                    UiNode::input("draft_password")
                        .label(t.new_password())
                        .bind("draftPassword")
                        .obscure(true)
                        .build(),
                ],
            )
            .submit(
                t.common().save(),
                UiActionSpec::remote("reset_password").with_send_keys(["draftPassword"]),
            ),
        )
        .sheet(
            "tailscale",
            sheet(
                t.serve(),
                8.0,
                vec![UiNode::row(
                    8.0,
                    vec![
                        serve_toggle,
                        when(
                            "serve",
                            vec![btn(
                                "copy_serve_url",
                                t.copy_link(),
                                "copy",
                                UiActionSpec::copy("{{serveUrl}}"),
                            )],
                        ),
                    ],
                )],
            ),
        )
        .sheet(
            "uninstall",
            sheet(
                t.uninstall(),
                8.0,
                vec![
                    UiNode::text(t.uninstall_hint()).build(),
                    UiNode::switch("purge", t.purge()).bind("purge").build(),
                    UiNode::button("uninstall_yes", t.uninstall())
                        .destructive(true)
                        .action(UiActionSpec::remote("start_uninstall").with_send_keys(["purge"]))
                        .build(),
                ],
            ),
        )
        .init_action("sync")
        .refresh_action("sync")
        .poll(5000, "refresh")
        .header_action(UiHeaderAction::new(
            "sync",
            t.common().refresh(),
            "refresh",
            UiActionSpec::remote("sync"),
        ))
}

/// App's summary of a host: the app draws the icon, title and chevron, so this
/// is just the state chip and the address it binds.
pub(crate) fn build_summary(t: &L10n, mode: &str, running: bool, host: &str, port: u16) -> UiNode {
    if mode == "none" {
        return UiNode::hidden();
    }
    let (state, tone) = if running {
        (t.common().running(), UiTone::Success)
    } else {
        (t.common().stopped(), UiTone::Danger)
    };
    UiNode::column(
        6.0,
        vec![
            UiNode::badge(state).tone(tone).build(),
            UiNode::text(format!("{host}:{port}")).build(),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_roundtrips_and_localizes() {
        let spec = build_spec(Lang::En);
        let encoded = spec.to_json().unwrap();
        let decoded: UiSpec = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, spec);
        assert!(build_spec(Lang::Zh).to_json().unwrap().contains("卸载"));
        assert!(
            build_spec(Lang::ZhTw)
                .to_json()
                .unwrap()
                .contains("解除安裝")
        );
        assert!(
            serde_json::to_value(&spec).unwrap()["initialState"]
                .as_object()
                .unwrap()
                .len()
                <= 64
        );
    }

    #[test]
    fn serve_and_listen_controls_allow_recovering_from_conflict() {
        let t = L10n(Lang::Zh);
        let controls = |host, serve| serve_controls(&t, host, serve).patch;
        let serve = Serve::Monitor {
            url: "https://box.ts.net:3770/".into(),
        };
        assert_eq!(controls(ALL, &Serve::Off)["serveBlocked"], true);
        assert_eq!(controls(LOOPBACK, &Serve::Off)["serveBlocked"], false);
        assert_eq!(controls(ALL, &serve)["serveLabel"], t.common().enabled());
        assert_eq!(controls(LOOPBACK, &Serve::Other)["serve"], false);
        assert_eq!(controls(LOOPBACK, &Serve::Other)["serveBlocked"], true);
    }

    #[test]
    fn summary_reports_state_and_address() {
        let t = L10n(Lang::En);
        let none = build_summary(&t, "none", false, LOOPBACK, 3770);
        assert_eq!(none, UiNode::hidden());
        let json = serde_json::to_value(build_summary(&t, "user", true, LOOPBACK, 3770)).unwrap();
        let text = json.to_string();
        assert!(text.contains(t.common().running()));
        assert!(text.contains("127.0.0.1:3770"));
    }
}
