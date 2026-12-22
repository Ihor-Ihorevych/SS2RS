//! The little XML the router speaks: finding elements by name in a device description and in SOAP answers, and building
//! SOAP requests. This is a scanner, not a parser: it never recurses, never allocates more than the input and cannot panic.

/// The most elements of one name that are returned.
const MAX_ELEMENTS: usize = 64;

/// The text with the five predefined entities replaced (anything else stays as it is).
pub(super) fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let known = [
            ("&amp;", '&'),
            ("&lt;", '<'),
            ("&gt;", '>'),
            ("&quot;", '"'),
            ("&apos;", '\''),
        ];
        match known.iter().find(|(e, _)| rest.starts_with(e)) {
            Some((e, c)) => {
                out.push(*c);
                rest = &rest[e.len()..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The text escaped for use inside an element.
pub(super) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// The name of the tag that starts at `tag` (the text after `<`), without a namespace prefix, and whether it is a closing tag.
fn tag_name(tag: &str) -> Option<(&str, bool)> {
    let (closing, tag) = match tag.strip_prefix('/') {
        Some(t) => (true, t),
        None => (false, tag),
    };
    if tag.starts_with(['!', '?']) {
        return None;
    }
    let end = tag
        .find(|c: char| c == '>' || c == '/' || c.is_whitespace())
        .unwrap_or(tag.len());
    let full = &tag[..end];
    Some((full.rsplit(':').next().unwrap_or(full), closing))
}

/// The inner text of every element called `name` (a namespace prefix is ignored), at most [`MAX_ELEMENTS`]. An element
/// inside one of the same name is not looked into.
pub(super) fn elements<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut at = 0;
    while out.len() < MAX_ELEMENTS {
        let Some(i) = xml[at..].find('<') else { break };
        let open = at + i + 1;
        at = open;
        let Some((found, false)) = tag_name(&xml[open..]) else {
            continue;
        };
        if found != name {
            continue;
        }
        let Some(gt) = xml[open..].find('>') else {
            break;
        };
        let start = open + gt + 1;
        if xml[open..start].ends_with("/>") {
            out.push("");
            at = start;
            continue;
        }
        // The closing tag with the same name.
        let mut scan = start;
        let mut end = None;
        while let Some(j) = xml[scan..].find("</") {
            let close = scan + j;
            if tag_name(&xml[close + 1..]) == Some((name, true)) {
                end = Some(close);
                break;
            }
            scan = close + 2;
        }
        let Some(end) = end else { break };
        out.push(&xml[start..end]);
        at = end;
    }
    out
}

/// The inner text of the first element called `name`, unescaped and trimmed.
pub(super) fn text_of(xml: &str, name: &str) -> Option<String> {
    elements(xml, name)
        .first()
        .map(|t| unescape(t.trim()).trim().to_owned())
}

/// A SOAP request body for `action` of `service`.
pub(super) fn envelope(service: &str, action: &str, args: &[(&str, String)]) -> String {
    let mut body = String::new();
    for (name, value) in args {
        body.push_str(&format!("<{name}>{}</{name}>", escape(value)));
    }
    format!(
        "<?xml version=\"1.0\"?>\r\n<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>\
         <u:{action} xmlns:u=\"{service}\">{body}</u:{action}></s:Body></s:Envelope>\r\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elements_are_found_by_local_name() {
        let xml = "<root><a:service><serviceType> t1 </serviceType><controlURL>/c?a=1&amp;b=2</controlURL></a:service>\
                   <service><serviceType>t2</serviceType></service><empty/></root>";
        let services = elements(xml, "service");
        assert_eq!(services.len(), 2);
        assert_eq!(text_of(services[0], "serviceType").as_deref(), Some("t1"));
        assert_eq!(
            text_of(services[0], "controlURL").as_deref(),
            Some("/c?a=1&b=2")
        );
        assert_eq!(text_of(services[1], "controlURL"), None);
        assert_eq!(elements(xml, "empty"), vec![""]);
        assert_eq!(elements(xml, "root").len(), 1);
    }

    #[test]
    fn broken_xml_gives_nothing_and_never_panics() {
        for xml in [
            "",
            "<",
            "<service",
            "<service>",
            "<service></servic",
            "</service>",
            "<service><service></service>",
            "<!-- <service>x</service> -->",
            "<?xml?><service\u{1F600}>é</service>",
            "<a:b:c>x</c>",
            "<s>\u{e9}</",
            "<service/>",
            "<<<<>>>></></>",
        ] {
            let _ = elements(xml, "service");
            let _ = text_of(xml, "service");
        }
        assert_eq!(elements("<service>", "service"), Vec::<&str>::new());
        assert_eq!(elements("<service>x", "service"), Vec::<&str>::new());
    }

    #[test]
    fn many_elements_are_capped() {
        let xml = "<service>x</service>".repeat(1000);
        assert_eq!(elements(&xml, "service").len(), MAX_ELEMENTS);
    }

    #[test]
    fn text_is_escaped_and_unescaped() {
        assert_eq!(escape("a<b>&\"'\n"), "a&lt;b&gt;&amp;&quot;&apos;");
        assert_eq!(
            unescape("a&lt;b&gt;&amp;&quot;&apos;&bogus; &"),
            "a<b>&\"'&bogus; &"
        );
        let e = envelope("urn:x:service:S:1", "Do", &[("NewA", "1<2".into())]);
        assert!(e.contains("<u:Do xmlns:u=\"urn:x:service:S:1\"><NewA>1&lt;2</NewA></u:Do>"));
    }
}
