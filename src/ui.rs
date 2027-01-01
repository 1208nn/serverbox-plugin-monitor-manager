use crate::l10n::L10n;
use sbm_plugin_sdk::{
    UiActionSpec, UiHeaderAction, UiNode, UiSheetSpec, UiSpec,
    i18n::Lang,
};
use serde_json::json;

fn btn(id: &str, label: &str, icon: &str, action: UiActionSpec) -> UiNode {
    UiNode::button(id, label).icon(icon).action(action).build()
}
fn rbtn(id: &str, label: &str, icon: &str, action: &str) -> UiNode {
    btn(id, label, icon, UiActionSpec::remote(action))
}
fn sbtn(id: &str, label: &str, icon: &str, sheet: &str) -> UiNode {
    btn(id, label, icon, UiActionSpec::open_sheet(sheet))
}
fn when(key: &str, children: Vec<UiNode>) -> UiNode {
    UiNode::cond(key).truthy(true).then(children).build()
}
fn sheet(title: &str, spacing: f32, children: Vec<UiNode>) -> UiSheetSpec {
    UiSheetSpec::new(title, UiNode::column(spacing, children))
}

pub(crate) fn build_spec(lang: Lang) -> UiSpec {
    let t = L10n(lang);
    let info = UiNode::column(6.0, vec![
        UiNode::kv_bound(t.mode(), "modeLabel", true),
        UiNode::kv_bound(t.common().state(), "stateLabel", false),
        UiNode::kv_bound(t.port(), "port", true),
    ]);
    let initial = when("hasInitial", vec![UiNode::card(Some(t.initial_password()), vec![
        UiNode::text("").text_key("initialPassword").monospace(true).build(),
        UiNode::row(8.0, vec![
            btn("copy_initial", t.copy(), "copy", UiActionSpec::copy("{{initialPassword}}")),
            rbtn("dismiss_initial", t.dismiss(), "close", "dismiss_initial"),
        ]),
    ])]);
    let serve_toggle = UiNode::cond("serve").truthy(true)
        .then(vec![rbtn("serve_off", t.serve_off(), "stop", "serve_off")])
        .otherwise(vec![rbtn("serve_on", t.common().enable(), "shield", "serve_on")]).build();
    let actions = UiNode::cond("installed").truthy(true).then(vec![
        UiNode::row(8.0, vec![
            rbtn("restart", t.restart(), "power", "restart"),
            rbtn("upgrade", t.upgrade(), "refresh", "upgrade"),
        ]),
        UiNode::switch("allow_http", t.allow_http())
            .subtitle(t.allow_http_hint()).bind("insecure")
            .action(UiActionSpec::remote("toggle_insecure")).build(),
        when("tailscale", vec![
            UiNode::kv_bound(t.serve(), "serveLabel", false),
            sbtn("serve", t.serve(), "network", "tailscale"),
        ]),
        UiNode::row(8.0, vec![
            sbtn("password", t.password(), "key", "password"),
            UiNode::button("uninstall", t.uninstall()).destructive(true).icon("delete")
                .action(UiActionSpec::open_sheet("uninstall")).build(),
        ]),
    ]).otherwise(vec![
        UiNode::button("install", t.common().install()).primary(true).icon("add")
            .action(UiActionSpec::remote("install_picker")).build(),
    ]).build();

    UiSpec::new(UiNode::column(12.0, vec![info, initial, actions]))
        .state("installed", json!(false))
        .state("modeLabel", json!(t.not_installed()))
        .state("stateLabel", json!(t.common().stopped()))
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
        .sheet("install_mode", sheet(t.common().install(), 8.0, vec![
            UiNode::text(t.install_hint()).build(),
            UiNode::item_list("install_users", "userRows", "id", "title")
                .row_action(UiActionSpec::remote("install_for_user").with_from_row("user", "name"))
                .build(),
            rbtn("install_system", t.install_system(), "settings_applications", "install_system"),
        ]))
        .sheet("password", sheet(t.password(), 10.0, vec![
            UiNode::text(t.password_hint()).build(),
            UiNode::input("draft_password").label(t.password())
                .bind("draftPassword").obscure(true).build(),
            rbtn("generate", t.generate(), "refresh", "generate_password"),
        ]).submit(t.common().save(), UiActionSpec::remote("reset_password").with_send_keys(["draftPassword"])))
        .sheet("tailscale", sheet(t.serve(), 8.0, vec![
            UiNode::text(t.serve_hint()).build(),
            UiNode::kv_bound(t.serve(), "serveLabel", false),
            serve_toggle,
            when("serve", vec![rbtn("copy_serve_url", t.copy_link(), "copy", "copy_serve_url")]),
        ]))
        .sheet("uninstall", sheet(t.uninstall(), 8.0, vec![
            UiNode::text(t.uninstall_hint()).build(),
            UiNode::switch("purge", t.purge()).bind("purge").build(),
            UiNode::button("uninstall_yes", t.uninstall()).destructive(true)
                .action(UiActionSpec::remote("start_uninstall").with_send_keys(["purge"])).build(),
        ]))
        .init_action("sync").refresh_action("sync").poll(5000, "refresh")
        .header_action(UiHeaderAction::new("sync", t.common().refresh(), "refresh", UiActionSpec::remote("sync")))
}

pub(crate) fn build_card(t: &L10n, mode: &str, running: bool, port: u16) -> UiNode {
    if mode == "none" {
        return UiNode::hidden();
    }
    let state = if running { t.common().running() } else { t.common().stopped() };
    UiNode::card(
        Some(t.title()),
        vec![UiNode::text(format!("{state} · :{port}")).build()],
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
        assert!(build_spec(Lang::ZhTw).to_json().unwrap().contains("解除安裝"));
        assert!(serde_json::to_value(&spec).unwrap()["initialState"].as_object().unwrap().len() <= 64);
    }

    #[test]
    fn card_reports_state_without_a_host() {
        let t = L10n(Lang::En);
        assert_eq!(build_card(&t, "none", false, 3770), UiNode::hidden());
        assert!(matches!(build_card(&t, "user", true, 3770), UiNode::Card { .. }));
    }
}
