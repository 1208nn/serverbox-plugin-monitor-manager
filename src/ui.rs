use sbm_plugin_sdk::{
    UiActionSpec, UiHeaderAction, UiNode, UiSheetSpec, UiSpec,
    i18n::{Lang, pick_zh_tw},
};
use serde_json::json;

pub(crate) struct T(pub(crate) Lang);

macro_rules! messages {
    ($($name:ident = ($en:literal, $zh:literal)),* $(,)?) => {
        impl T { $(pub(crate) fn $name(&self) -> &'static str { self.s($en, $zh) })* }
    };
}

messages! {
    title = ("Monitor Manager", "Monitor 管理器"),
    install = ("Install", "安装"),
    uninstall = ("Uninstall", "卸载"),
    upgrade = ("Upgrade", "升级"),
    restart = ("Restart", "重启"),
    install_system = ("Install as a system service", "安装为系统服务"),
    install_hint = ("Choose the account the Monitor runs as.", "选择 Monitor 以哪个账号运行。"),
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
    password_hint = ("Type a new password, or generate one.", "输入新密码，或生成一个。"),
    generate = ("Generate", "生成"),
    save = ("Reset", "重置"),
    empty_password = ("Enter or generate a password first", "请先输入或生成密码"),
    password_too_short = ("Password must be at least 8 characters", "密码至少 8 位"),
    done = ("Done", "完成"),
    failed = ("Failed", "失败"),
    refresh = ("Refresh", "刷新"),
    uninstall_hint = ("Stops the service and removes the program.", "停止服务并删除程序。"),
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

    pub(crate) fn mode_label(&self, mode: &str, target: &str) -> String {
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

fn btn(id: &str, label: &str, icon: Option<&str>, action: UiActionSpec) -> UiNode {
    let b = UiNode::button(id, label).action(action);
    if let Some(i) = icon { b.icon(i) } else { b }.build()
}
fn rbtn(id: &str, label: &str, icon: Option<&str>, action: &str) -> UiNode {
    btn(id, label, icon, UiActionSpec::remote(action))
}
fn sbtn(id: &str, label: &str, icon: &str, sheet: &str) -> UiNode {
    btn(id, label, Some(icon), UiActionSpec::open_sheet(sheet))
}
fn when(key: &str, children: Vec<UiNode>) -> UiNode {
    UiNode::cond(key).truthy(true).then(children).build()
}
fn sheet(title: &str, spacing: f32, children: Vec<UiNode>) -> UiSheetSpec {
    UiSheetSpec::new(title, UiNode::column(spacing, children))
}

pub(crate) fn build_spec(lang: Lang) -> UiSpec {
    let t = T(lang);
    let info = UiNode::column(6.0, vec![
        UiNode::kv_bound(t.mode(), "modeLabel", true),
        UiNode::kv_bound(t.state(), "stateLabel", false),
        UiNode::kv_bound(t.port(), "port", true),
    ]);
    let initial = when("hasInitial", vec![UiNode::card(Some(t.initial_password()), vec![
        UiNode::text("").text_key("initialPassword").monospace(true).build(),
        UiNode::row(8.0, vec![
            btn("copy_initial", t.copy(), Some("copy"), UiActionSpec::copy("{{initialPassword}}")),
            rbtn("dismiss_initial", t.dismiss(), None, "dismiss_initial"),
        ]),
    ])]);
    let serve_toggle = UiNode::cond("serve").truthy(true)
        .then(vec![rbtn("serve_off", t.serve_off(), Some("stop"), "serve_off")])
        .otherwise(vec![rbtn("serve_on", t.serve_on(), Some("shield"), "serve_on")]).build();
    let actions = UiNode::cond("installed").truthy(true).then(vec![
        UiNode::row(8.0, vec![
            rbtn("restart", t.restart(), Some("power"), "restart"),
            rbtn("upgrade", t.upgrade(), Some("refresh"), "upgrade"),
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
        UiNode::button("install", t.install()).primary(true).icon("add")
            .action(UiActionSpec::remote("install_picker")).build(),
    ]).build();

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
        .sheet("install_mode", sheet(t.install(), 8.0, vec![
            UiNode::text(t.install_hint()).build(),
            UiNode::item_list("install_users", "userRows", "id", "title")
                .row_action(UiActionSpec::remote("install_for_user").with_from_row("user", "name"))
                .build(),
            rbtn("install_system", t.install_system(), Some("settings_applications"), "install_system"),
        ]))
        .sheet("password", sheet(t.password(), 10.0, vec![
            UiNode::text(t.password_hint()).build(),
            UiNode::input("draft_password").label(t.password())
                .bind("draftPassword").obscure(true).build(),
            rbtn("generate", t.generate(), Some("refresh"), "generate_password"),
        ]).submit(t.save(), UiActionSpec::remote("reset_password").with_send_keys(["draftPassword"])))
        .sheet("tailscale", sheet(t.serve(), 8.0, vec![
            UiNode::text(t.serve_hint()).build(),
            UiNode::kv_bound(t.serve(), "serveLabel", false),
            serve_toggle,
            when("serve", vec![rbtn("copy_serve_url", t.copy_link(), Some("copy"), "copy_serve_url")]),
        ]))
        .sheet("uninstall", sheet(t.uninstall(), 8.0, vec![
            UiNode::text(t.uninstall_hint()).build(),
            UiNode::switch("purge", t.purge()).bind("purge").build(),
            UiNode::button("uninstall_yes", t.uninstall()).destructive(true)
                .action(UiActionSpec::remote("start_uninstall").with_send_keys(["purge"])).build(),
        ]))
        .init_action("sync").refresh_action("sync").poll(5000, "refresh")
        .header_action(UiHeaderAction::new("sync", t.refresh(), "refresh", UiActionSpec::remote("sync")))
}

pub(crate) fn build_card(t: &T, mode: &str, running: bool, port: u16) -> UiNode {
    let body = match mode {
        "none" => t.not_installed().to_string(),
        _ if running => format!("{} · :{port}", t.running()),
        _ => format!("{} · :{port}", t.stopped()),
    };
    UiNode::card(Some(t.title()), vec![UiNode::text(body).build()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_reports_state_without_a_host() {
        let t = T(Lang::En);
        assert!(matches!(build_card(&t, "none", false, 3770), UiNode::Card { .. }));
        assert!(matches!(build_card(&t, "user", true, 3770), UiNode::Card { .. }));
    }
}
