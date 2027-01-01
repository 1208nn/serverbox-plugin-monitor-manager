pub(crate) const ALL: &str = "0.0.0.0";
pub(crate) const LOOPBACK: &str = "127.0.0.1";

pub(crate) fn set_insecure(text: &str, on: bool) -> String {
    set_value(
        text,
        "remote_access",
        "allow_insecure",
        if on { "true" } else { "false" },
    )
}

pub(crate) fn set_host(text: &str, host: &str) -> String {
    set_value(text, "server", "host", &format!("\"{host}\""))
}

fn set_value(text: &str, section: &str, key: &str, value: &str) -> String {
    let header = format!("[{section}]");
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let entry = format!("{key} = {value}");
    let mut offset = 0;
    let mut found = false;
    for line in text.split_inclusive('\n') {
        let code = line.split('#').next().unwrap().trim_end();
        let head = code
            .trim_start()
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'));
        if let Some(name) = head {
            if found {
                break;
            }
            found = name.trim() == section;
        } else if found
            && let Some((name, old)) = code.split_once('=')
            && name.trim() == key
        {
            let end = offset + code.len();
            let mut out = text.to_owned();
            out.replace_range(end - old.trim().len()..end, value);
            return out;
        }
        offset += line.len();
    }
    let (before, after) = text.split_at(offset);
    let mut out = before.to_owned();
    if !before.is_empty() && !before.ends_with('\n') {
        out.push_str(newline);
    }
    if !found {
        if !before.is_empty() {
            out.push_str(newline);
        }
        out.push_str(&header);
        out.push_str(newline);
    }
    format!("{out}{entry}{newline}{after}")
}

/// The file is a short notice with a `password:` line; only that value is
/// shown and copied.
pub(crate) fn parse_initial(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (label, value) = line.split_once(':')?;
        let value = value.trim();
        (label.trim().eq_ignore_ascii_case("password") && !value.is_empty())
            .then(|| value.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_allow_insecure_in_place() {
        let out = set_insecure(
            "[server]\nport = 3770\n\n[remote_access]\nallow_insecure = false\n",
            true,
        );
        assert!(out.contains("allow_insecure = true") && out.contains("[server]\nport = 3770"));
        assert!(
            set_insecure("[remote_access]\n# allow_insecure = false\n", true)
                .contains("allow_insecure = true")
        );
        assert!(
            set_insecure("[remote_access]\n  # allow_insecure = false\n", true)
                .contains("allow_insecure = true")
        );
        assert!(
            set_insecure("[remote_access]\n# something else\n", true)
                .contains("# something else\nallow_insecure = true")
        );
        assert!(
            set_insecure("[server]\nport = 3770\n", true)
                .contains("[server]\nport = 3770\n\n[remote_access]\nallow_insecure = true\n")
        );
        assert!(
            set_insecure("[remote_access]\nallow_insecure = true\n", false)
                .contains("allow_insecure = false")
        );
    }

    #[test]
    fn preserves_comments_spacing_and_line_endings() {
        let text = "[other]\r\nhost = 'other'\r\n[server] # settings\r\n# host = 'example'\r\n  host='0.0.0.0'  # public";
        assert_eq!(
            set_host(text, LOOPBACK),
            text.replace("'0.0.0.0'", "\"127.0.0.1\"")
        );
        let text = "[remote_access]\r\n# allow_insecure = false\r\n[other]\r\n";
        assert_eq!(
            set_insecure(text, true),
            text.replace("[other]", "allow_insecure = true\r\n[other]")
        );
    }

    #[test]
    fn moves_host_within_the_server_section() {
        let out = set_host(
            "[server]\nhost = \"0.0.0.0\"\nport = 3770\n\n[remote_access]\n",
            "127.0.0.1",
        );
        assert!(
            out.contains("[server]\nhost = \"127.0.0.1\"\nport = 3770"),
            "{out}"
        );
        assert!(
            set_host("[server]\nport = 3770\n", "127.0.0.1")
                .contains("port = 3770\nhost = \"127.0.0.1\"")
        );
        assert!(set_host("port = 3770\n", "127.0.0.1").contains("[server]\nhost = \"127.0.0.1\""));
    }

    #[test]
    fn finds_a_section_whatever_its_spacing() {
        let text = "[ server ]\nport = 3770\n";
        let out = set_host(text, LOOPBACK);
        assert_eq!(out, "[ server ]\nport = 3770\nhost = \"127.0.0.1\"\n");
    }

    #[test]
    fn parses_initial_password() {
        let file = "Initial ServerBox Monitor password\npassword: hunter2xyz\nChange the password, then securely delete this file.\n";
        assert_eq!(parse_initial(file).as_deref(), Some("hunter2xyz"));
        assert_eq!(parse_initial("nothing here\n"), None);
    }
}
