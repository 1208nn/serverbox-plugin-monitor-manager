use crate::config::LOOPBACK;
use serde_json::Value;

#[derive(Debug, PartialEq)]
pub(crate) enum Serve {
    Off,
    Other,
    Unknown,
    Monitor { url: String },
}

impl Serve {
    pub(crate) fn parse(json: &str, port: u16) -> Self {
        let Ok(status) = serde_json::from_str::<Value>(json) else {
            return Self::Unknown;
        };
        let suffix = format!(":{port}");
        let tcp = &status["TCP"][port.to_string()];
        let mut sites = status["Web"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(name, _)| name.ends_with(&suffix));
        let Some((name, site)) = sites.next() else {
            return if tcp.is_null() {
                Self::Off
            } else {
                Self::Other
            };
        };
        let handlers = &site["Handlers"];
        let proxy = handlers["/"]["Proxy"]
            .as_str()
            .unwrap_or_default()
            .trim_end_matches('/');
        // Turning off a port also removes every other handler on it.
        if tcp["HTTPS"] != true
            || sites.next().is_some()
            || !handlers.as_object().is_some_and(|h| h.len() == 1)
            || ![LOOPBACK, "localhost"]
                .iter()
                .any(|host| proxy == format!("http://{host}:{port}"))
        {
            return Self::Other;
        }

        Self::Monitor {
            url: format!("https://{name}/"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = r#"{"TCP":{"3770":{"HTTPS":true}},"Web":{"box.ts.net:3770":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:3770"}}}}}"#;

    #[test]
    fn reads_the_monitor_url() {
        assert_eq!(
            Serve::parse(STATUS, 3770),
            Serve::Monitor {
                url: "https://box.ts.net:3770/".into()
            }
        );
    }

    #[test]
    fn distinguishes_missing_tools_and_other_mappings() {
        assert_eq!(Serve::parse(STATUS, 3771), Serve::Off);
        assert_eq!(
            Serve::parse(&STATUS.replace("127.0.0.1:3770", "127.0.0.1:8080"), 3770),
            Serve::Other
        );
        assert_eq!(
            Serve::parse(&STATUS.replace("\"/\":", "\"/app\":{},\"/\":"), 3770),
            Serve::Other
        );
        assert_eq!(Serve::parse("not json", 3770), Serve::Unknown);
    }
}
