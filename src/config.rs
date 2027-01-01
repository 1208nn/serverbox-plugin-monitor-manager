use serde_json::Value;

/// Sets `[remote_access] allow_insecure` and leaves every other byte alone.
pub(crate) fn set_insecure(text: &str, on: bool) -> String {
    let value = if on { "allow_insecure = true" } else { "allow_insecure = false" };
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    if let Some(header) = lines.iter().position(|l| l.trim() == "[remote_access]") {
        let end = lines[header + 1..].iter().position(|l| l.trim_start().starts_with('['))
            .map_or(lines.len(), |o| header + 1 + o);
        match (header + 1..end).find(|&i| is_allow_insecure(&lines[i])) {
            Some(at) => lines[at] = value.to_string(),
            None => lines.insert(end, value.to_string()),
        }
    } else {
        if lines.last().is_some_and(|l| !l.trim().is_empty()) { lines.push(String::new()); }
        lines.push("[remote_access]".to_string());
        lines.push(value.to_string());
    }
    format!("{}\n", lines.join("\n"))
}

/// Whether `[remote_access] allow_insecure` is currently enabled.
pub(crate) fn insecure_enabled(text: &str) -> bool {
    let mut in_section = false;
    text.lines().any(|line| {
        let line = line.trim();
        if line.starts_with('[') { in_section = line == "[remote_access]"; return false; }
        in_section && !line.starts_with('#') && line.split_once('=').is_some_and(|(k, v)| {
            k.trim() == "allow_insecure" && v.split_whitespace().next() == Some("true")
        })
    })
}

/// The file is a short notice with a `password:` line; only that value is
/// shown and copied.
pub(crate) fn parse_initial(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (label, value) = line.split_once(':')?;
        let value = value.trim();
        (label.trim().eq_ignore_ascii_case("password") && !value.is_empty()).then(|| value.to_string())
    })
}

fn is_allow_insecure(line: &str) -> bool {
    let line = line.trim_start().trim_start_matches('#').trim();
    line.strip_prefix("allow_insecure").is_some_and(|rest| rest.trim_start().starts_with('='))
}

/// Whether `tailscale serve status --json` exposes HTTPS on [port].
pub(crate) fn serves_port(json: &str, port: u16) -> bool {
    let Ok(status) = serde_json::from_str::<Value>(json) else { return false; };
    let port = port.to_string();
    status["TCP"][port.as_str()]["HTTPS"].as_bool().unwrap_or(false)
        || status["Web"].as_object()
            .is_some_and(|web| web.keys().any(|host| host.ends_with(&format!(":{port}"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_allow_insecure_in_place() {
        let out = set_insecure("[server]\nport = 3770\n\n[remote_access]\nallow_insecure = false\n", true);
        assert!(out.contains("allow_insecure = true") && out.contains("[server]\nport = 3770"));
        assert!(set_insecure("[remote_access]\n# allow_insecure = false\n", true).contains("allow_insecure = true"));
        assert!(set_insecure("[remote_access]\n  # allow_insecure = false\n", true).contains("allow_insecure = true"));
        assert!(set_insecure("[remote_access]\n# something else\n", true).contains("# something else\nallow_insecure = true"));
        assert!(set_insecure("[server]\nport = 3770\n", true).contains("[server]\nport = 3770\n\n[remote_access]\nallow_insecure = true\n"));
        assert!(set_insecure("[remote_access]\nallow_insecure = true\n", false).contains("allow_insecure = false"));
    }

    #[test]
    fn reads_insecure_from_the_file() {
        assert!(insecure_enabled("[remote_access]\nallow_insecure = true\n"));
        assert!(!insecure_enabled("[remote_access]\nallow_insecure = false\n"));
        assert!(!insecure_enabled("[remote_access]\n# allow_insecure = true\n"));
        assert!(!insecure_enabled("[other]\nallow_insecure = true\n"));
    }

    #[test]
    fn parses_password_and_tailscale() {
        let file = "Initial ServerBox Monitor password\npassword: hunter2xyz\nChange the password, then securely delete this file.\n";
        assert_eq!(parse_initial(file).as_deref(), Some("hunter2xyz"));
        assert_eq!(parse_initial("nothing here\n"), None);
        let json = r#"{"TCP":{"3770":{"HTTPS":true}},"Web":{"box.tailnet.ts.net:3770":{"Handlers":{}}}}"#;
        assert!(serves_port(json, 3770));
        assert!(!serves_port(json, 443));
        assert!(!serves_port("{}", 3770));
        assert!(!serves_port("not json", 3770));
        assert!(serves_port(r#"{"Web":{"box.ts.net:443":{}}}"#, 443));
    }
}
