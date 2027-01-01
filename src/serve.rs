use crate::config::{ALL, LOOPBACK};
use serde_json::Value;

#[derive(Debug, PartialEq)]
pub(crate) enum Serve {
    Off,
    Other,
    Unknown,
    Monitor { url: String, listeners: Listeners },
}

#[derive(Debug, PartialEq)]
pub(crate) enum Listeners {
    Unknown,
    Inactive,
    Ipv4,
    Ipv6,
    Dual,
}

impl Serve {
    pub(crate) fn parse(output: &str, port: u16, running: bool) -> Self {
        let Some((listeners, json)) = output.split_once("---\n") else { return Self::Unknown };
        let Ok(status) = serde_json::from_str::<Value>(json) else { return Self::Unknown };
        let suffix = format!(":{port}");
        let tcp = &status["TCP"][port.to_string()];
        let mut sites = status["Web"].as_object().into_iter().flatten()
            .filter(|(name, _)| name.ends_with(&suffix));
        let Some((name, site)) = sites.next() else {
            return if tcp.is_null() { Self::Off } else { Self::Other };
        };
        let handlers = &site["Handlers"];
        let proxy = handlers["/"]["Proxy"].as_str().unwrap_or_default().trim_end_matches('/');
        // Turning off a port also removes every other handler on it.
        if tcp["HTTPS"] != true || sites.next().is_some()
            || !handlers.as_object().is_some_and(|h| h.len() == 1)
            || ![LOOPBACK, "localhost"].iter().any(|host| proxy == format!("http://{host}:{port}"))
        {
            return Self::Other;
        }

        Self::Monitor {
            url: format!("https://{name}/"),
            listeners: Listeners::detect(listeners, &suffix, running),
        }
    }
}

impl Listeners {
    fn detect(output: &str, suffix: &str, running: bool) -> Self {
        if !running { return Self::Inactive; }
        if output.is_empty() { return Self::Unknown; }
        let mut ipv4 = false;
        let mut ipv6 = false;
        let mut backend = false;
        for local in output.lines().filter_map(|line| line.split_whitespace().nth(3)) {
            let Some(addr) = local.strip_suffix(suffix) else { continue };
            let ip = addr.split('%').next().unwrap().trim_matches(['[', ']']);
            if matches!(ip, LOOPBACK | ALL | "*") {
                backend = true;
            } else if output.lines().any(|line| line == ip) {
                if ip.contains(':') { ipv6 = true } else { ipv4 = true }
            }
        }
        match (backend, ipv4, ipv6) {
            (true, true, true) => Self::Dual,
            (true, true, false) => Self::Ipv4,
            (true, false, true) => Self::Ipv6,
            _ => Self::Inactive,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = r#"{"TCP":{"3770":{"HTTPS":true}},"Web":{"box.ts.net:3770":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:3770"}}}}}"#;
    const V6: &str = "LISTEN 0 4096 [fd7a::1]%tailscale0:3770 [::]:*\n";
    const V4: &str = "LISTEN 0 4096 100.64.0.1%tailscale0:3770 0.0.0.0:*\n";
    const LOCAL: &str = "LISTEN 0 1024 127.0.0.1:3770 0.0.0.0:*\n";

    fn probe(sockets: &str) -> Listeners {
        Listeners::detect(&format!("100.64.0.1\nfd7a::1\n{sockets}"), ":3770", true)
    }

    #[test]
    fn requires_both_backend_and_tailnet_listener() {
        assert_eq!(probe(&format!("{LOCAL}{V4}{V6}")), Listeners::Dual);
        assert_eq!(probe(&format!("{LOCAL}{V4}")), Listeners::Ipv4);
        let wildcard = LOCAL.replace(LOOPBACK, ALL);
        assert_eq!(probe(&format!("{wildcard}{V6}")), Listeners::Ipv6);
        assert_eq!(probe(&format!("{V4}{V6}")), Listeners::Inactive);
        let lan = V4.replace("100.64.0.1", "192.168.1.10");
        assert_eq!(probe(&format!("{LOCAL}{lan}")), Listeners::Inactive);
    }

    #[test]
    fn reads_url_and_checks_monitor_is_running() {
        let output = format!("100.64.0.1\n{LOCAL}{V4}---\n{STATUS}");
        assert_eq!(Serve::parse(&output, 3770, true), Serve::Monitor {
            url: "https://box.ts.net:3770/".into(), listeners: Listeners::Ipv4,
        });
        assert!(matches!(Serve::parse(&output, 3770, false), Serve::Monitor { listeners: Listeners::Inactive, .. }));
    }

    #[test]
    fn distinguishes_missing_tools_and_other_mappings() {
        let output = format!("---\n{STATUS}");
        assert!(matches!(Serve::parse(&output, 3770, true), Serve::Monitor { listeners: Listeners::Unknown, .. }));
        assert_eq!(Serve::parse(&output, 3771, true), Serve::Off);
        assert_eq!(Serve::parse(&output.replace("127.0.0.1:3770", "127.0.0.1:8080"), 3770, true), Serve::Other);
        assert_eq!(Serve::parse(&output.replace("\"/\":", "\"/app\":{},\"/\":"), 3770, true), Serve::Other);
        assert_eq!(Serve::parse("---\nnot json", 3770, true), Serve::Unknown);
    }
}
