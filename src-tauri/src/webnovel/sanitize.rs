use std::collections::HashMap;

/// Allowed tags in sanitized EPUB 3 XHTML chapter fragments.
const ALLOWED_TAGS: &[&str] = &[
    "p",
    "br",
    "ruby",
    "rb",
    "rt",
    "rp",
    "em",
    "strong",
    "i",
    "b",
    "span",
    "img",
    "hr",
    "blockquote",
    "div",
];

/// Void (self-closing) tags in XHTML.
const VOID_TAGS: &[&str] = &["br", "hr", "img"];

/// Tags whose entire inner content must be dropped.
const DROP_CONTENT_TAGS: &[&str] = &[
    "script", "style", "iframe", "object", "embed", "form", "input", "button", "select",
    "textarea", "svg", "noscript", "template", "audio", "video", "canvas", "head",
];

/// Result of sanitizing an HTML chapter fragment into valid XHTML body markup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SanitizedFragment {
    pub xhtml: String,
    /// Ordered list of deduplicated external image URLs referenced in the fragment.
    pub image_urls: Vec<String>,
}

/// Escapes XML special characters for text nodes and attribute values.
pub fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c if is_valid_xml_char(c) => out.push(c),
            _ => {}
        }
    }
    out
}

fn is_valid_xml_char(c: char) -> bool {
    let cp = c as u32;
    matches!(
        cp,
        0x09 | 0x0A | 0x0D | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF
    )
}

/// Decodes common HTML named and numeric entities into UTF-8 text.
pub fn decode_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(rel_semi) = input[i..].find(';') {
                if rel_semi > 1 && rel_semi <= 16 {
                    let entity = &input[i + 1..i + rel_semi];
                    if let Some(decoded) = decode_single_entity(entity) {
                        out.push_str(&decoded);
                        i += rel_semi + 1;
                        continue;
                    }
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn decode_single_entity(entity: &str) -> Option<String> {
    if let Some(hex) = entity.strip_prefix("#x").or_else(|| entity.strip_prefix("#X")) {
        let code = u32::from_str_radix(hex, 16).ok()?;
        let ch = char::from_u32(code)?;
        return is_valid_xml_char(ch).then(|| ch.to_string());
    }
    if let Some(dec) = entity.strip_prefix('#') {
        let code = dec.parse::<u32>().ok()?;
        let ch = char::from_u32(code)?;
        return is_valid_xml_char(ch).then(|| ch.to_string());
    }
    let mapped = match entity {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => "\u{00A0}",
        "ensp" => "\u{2002}",
        "emsp" => "\u{2003}",
        "thinsp" => "\u{2009}",
        "hellip" => "…",
        "mdash" => "—",
        "ndash" => "–",
        "lsquo" => "‘",
        "rsquo" => "’",
        "ldquo" => "“",
        "rdquo" => "”",
        "laquo" => "«",
        "raquo" => "»",
        "middot" => "·",
        "bull" => "•",
        "copy" => "©",
        "reg" => "®",
        "trade" => "™",
        "times" => "×",
        "divide" => "÷",
        "yen" => "¥",
        "rarr" => "→",
        "larr" => "←",
        "uarr" => "↑",
        "darr" => "↓",
        "hearts" => "♥",
        "spades" => "♠",
        "clubs" => "♣",
        "diams" => "♦",
        _ => return None,
    };
    Some(mapped.to_string())
}

/// Strips all HTML tags, converts `<br>` / block breaks to newlines, and decodes entities.
pub fn strip_html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut i = 0;
    let bytes = html.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if let Some(rel_end) = html[i..].find('>') {
                let raw_tag = &html[i + 1..i + rel_end];
                let name = parse_tag_name(raw_tag);
                if matches!(name.as_str(), "br" | "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3") {
                    if !out.ends_with('\n') && !out.is_empty() {
                        out.push('\n');
                    }
                }
                i += rel_end + 1;
                continue;
            }
        }
        let ch = html[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    let decoded = decode_html_entities(&out);
    let mut cleaned_lines: Vec<&str> = Vec::new();
    for line in decoded.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty() || !cleaned_lines.is_empty() {
            cleaned_lines.push(trimmed);
        }
    }
    while cleaned_lines.last().is_some_and(|l| l.is_empty()) {
        cleaned_lines.pop();
    }
    cleaned_lines.join("\n")
}

/// Resolves a candidate image `src` URL against a base page URL, rejecting dangerous schemes.
pub fn normalize_safe_image_url(raw_src: &str, base_url: Option<&str>) -> Option<String> {
    let decoded = decode_html_entities(raw_src);
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("javascript:")
        || lower.starts_with("data:")
        || lower.starts_with("vbscript:")
        || lower.starts_with("file:")
        || lower.starts_with("blob:")
    {
        return None;
    }
    let resolved = if trimmed.starts_with("//") {
        format!("https:{trimmed}")
    } else if lower.starts_with("http://") || lower.starts_with("https://") {
        trimmed.to_string()
    } else if let Some(base) = base_url.and_then(|b| url::Url::parse(b).ok()) {
        base.join(trimmed).ok()?.to_string()
    } else {
        return None;
    };
    let parsed = url::Url::parse(&resolved).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    if parsed.host_str().is_none() || !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    Some(parsed.to_string())
}

/// Sanitizes an arbitrary HTML chapter fragment into well-formed EPUB 3 XHTML.
///
/// - Only tags in `ALLOWED_TAGS` are kept.
/// - Tags in `DROP_CONTENT_TAGS` are removed along with their inner content.
/// - All `on*` handlers, `style`, `id`, and unsafe URLs are stripped.
/// - Safe `<img src="...">` URLs are extracted into `image_urls`; if `image_map` maps an
///   extracted URL to a relative EPUB path (e.g. `images/img_0001.jpg`), the `<img>` tag is
///   emitted with that local path, otherwise omitted when `image_map` is provided (or kept as
///   a placeholder marker during the extraction pass).
pub fn sanitize_html_to_xhtml(
    raw_html: &str,
    base_url: Option<&str>,
    image_map: Option<&HashMap<String, String>>,
) -> SanitizedFragment {
    let mut out = String::with_capacity(raw_html.len() + 64);
    let mut image_urls: Vec<String> = Vec::new();
    let mut open_stack: Vec<String> = Vec::new();
    let mut drop_stack: Vec<String> = Vec::new();

    let bytes = raw_html.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        // HTML comments: <!-- ... -->
        if raw_html[i..].starts_with("<!--") {
            if let Some(end) = raw_html[i + 4..].find("-->") {
                i += 4 + end + 3;
            } else {
                break;
            }
            continue;
        }

        if bytes[i] == b'<' {
            if let Some(tag_end) = find_tag_end(raw_html, i) {
                let inner = raw_html[i + 1..tag_end].trim();
                i = tag_end + 1;

                if inner.is_empty() || inner.starts_with('!') || inner.starts_with('?') {
                    continue;
                }

                let is_closing = inner.starts_with('/');
                let is_self_closing = !is_closing && inner.ends_with('/');
                let tag_body = inner
                    .trim_start_matches('/')
                    .trim_end_matches('/')
                    .trim();
                let tag_name = parse_tag_name(tag_body);
                if tag_name.is_empty() {
                    continue;
                }

                // Handle dropped-content subtrees (e.g. <script>...</script>)
                if !drop_stack.is_empty() {
                    if is_closing {
                        if let Some(pos) = drop_stack.iter().rposition(|t| t == &tag_name) {
                            drop_stack.truncate(pos);
                        }
                    } else if !is_self_closing && DROP_CONTENT_TAGS.contains(&tag_name.as_str()) {
                        drop_stack.push(tag_name);
                    }
                    continue;
                }

                if !is_closing && DROP_CONTENT_TAGS.contains(&tag_name.as_str()) {
                    if !is_self_closing {
                        drop_stack.push(tag_name);
                    }
                    continue;
                }

                if !ALLOWED_TAGS.contains(&tag_name.as_str()) {
                    // Unwrap disallowed non-dangerous tags (e.g. <a>, <font>, <section>) while keeping inner text.
                    continue;
                }

                if VOID_TAGS.contains(&tag_name.as_str()) {
                    if is_closing {
                        continue;
                    }
                    if tag_name == "img" {
                        let attrs = parse_attributes(tag_body);
                        let raw_src = attrs
                            .iter()
                            .find(|(k, _)| k == "src")
                            .or_else(|| attrs.iter().find(|(k, _)| k == "data-src"))
                            .map(|(_, v)| v.as_str());
                        if let Some(src_val) = raw_src {
                            if let Some(safe_url) = normalize_safe_image_url(src_val, base_url) {
                                if !image_urls.contains(&safe_url) {
                                    image_urls.push(safe_url.clone());
                                }
                                if let Some(map) = image_map {
                                    if let Some(local_path) = map.get(&safe_url) {
                                        let alt_text = attrs
                                            .iter()
                                            .find(|(k, _)| k == "alt")
                                            .map(|(_, v)| decode_html_entities(v))
                                            .unwrap_or_default();
                                        out.push_str("<img src=\"");
                                        out.push_str(&escape_xml(local_path));
                                        out.push_str("\" alt=\"");
                                        out.push_str(&escape_xml(&alt_text));
                                        out.push_str("\" class=\"wn-illust\" />");
                                    }
                                }
                            }
                        }
                    } else {
                        out.push('<');
                        out.push_str(&tag_name);
                        out.push_str(" />");
                    }
                    continue;
                }

                if is_closing {
                    if let Some(pos) = open_stack.iter().rposition(|t| t == &tag_name) {
                        while open_stack.len() > pos {
                            if let Some(closing) = open_stack.pop() {
                                out.push_str("</");
                                out.push_str(&closing);
                                out.push('>');
                            }
                        }
                    }
                    continue;
                }

                // Auto-close <p> if another <p> starts inside <p> (common in raw HTML)
                if tag_name == "p" && open_stack.last().map(String::as_str) == Some("p") {
                    open_stack.pop();
                    out.push_str("</p>");
                }

                if is_self_closing {
                    // Self-closing non-void tags like <span /> or <p /> -> emit empty balanced pair or skip
                    if tag_name == "p" {
                        out.push_str("<p><br /></p>");
                    }
                    continue;
                }

                // Emit opening tag with strictly sanitized attributes (only safe class names on span/p/div)
                let attrs = parse_attributes(tag_body);
                let safe_class = sanitize_class_attr(&tag_name, &attrs);
                out.push('<');
                out.push_str(&tag_name);
                if let Some(cls) = safe_class {
                    out.push_str(" class=\"");
                    out.push_str(&escape_xml(&cls));
                    out.push('"');
                }
                out.push('>');
                open_stack.push(tag_name);
                continue;
            }
        }

        // Plain text chunk until next '<'
        let next_lt = raw_html[i..].find('<').map(|rel| i + rel).unwrap_or(bytes.len());
        if drop_stack.is_empty() {
            let text_chunk = &raw_html[i..next_lt];
            let decoded = decode_html_entities(text_chunk);
            out.push_str(&escape_xml(&decoded));
        }
        i = next_lt;
    }

    // Close any remaining open tags to guarantee well-formed XHTML
    while let Some(closing) = open_stack.pop() {
        out.push_str("</");
        out.push_str(&closing);
        out.push('>');
    }

    SanitizedFragment {
        xhtml: out,
        image_urls,
    }
}

fn find_tag_end(html: &str, start_lt: usize) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut i = start_lt + 1;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i),
            None => {}
        }
        i += 1;
    }
    None
}

fn parse_tag_name(tag_body: &str) -> String {
    tag_body
        .trim_start_matches('/')
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == ':')
        .collect::<String>()
        .to_ascii_lowercase()
}

fn parse_attributes(tag_body: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();
    // Skip tag name
    let rest = tag_body
        .trim_start_matches('/')
        .trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '-' || c == ':');
    let bytes = rest.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let name = rest[name_start..i].to_ascii_lowercase();
        if name.is_empty() {
            i += 1;
            continue;
        }
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let val = if bytes[i] == b'"' || bytes[i] == b'\'' {
                let q = bytes[i];
                i += 1;
                let val_start = i;
                while i < bytes.len() && bytes[i] != q {
                    i += 1;
                }
                let v = rest[val_start..i].to_string();
                if i < bytes.len() {
                    i += 1;
                }
                v
            } else {
                let val_start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                rest[val_start..i].to_string()
            };
            attrs.push((name, val));
        } else {
            attrs.push((name, String::new()));
        }
    }
    attrs
}

fn sanitize_class_attr(tag_name: &str, attrs: &[(String, String)]) -> Option<String> {
    if !matches!(tag_name, "span" | "p" | "div") {
        return None;
    }
    let raw = attrs.iter().find(|(k, _)| k == "class").map(|(_, v)| v.as_str())?;
    let mut kept: Vec<&str> = Vec::new();
    for token in raw.split_whitespace() {
        match token {
            // Preserve Japanese emphasis dots / tate-chu-yoko if present
            "sesame" | "em-sesame" | "tcy" | "bouten" => kept.push(token),
            _ => {}
        }
    }
    if kept.is_empty() {
        None
    } else {
        Some(kept.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_japanese_ruby_and_strips_scripts_and_handlers() {
        let html = r#"<p onclick="alert(1)">これは<ruby>漢字<rp>(</rp><rt>かんじ</rt><rp>)</rp></ruby>です。<script>evil()</script><br>次の行</p><iframe src="https://evil.test">x</iframe>"#;
        let res = sanitize_html_to_xhtml(html, Some("https://syosetu.org/novel/1/1.html"), None);
        assert_eq!(
            res.xhtml,
            "<p>これは<ruby>漢字<rp>(</rp><rt>かんじ</rt><rp>)</rp></ruby>です。<br />次の行</p>"
        );
        assert!(res.image_urls.is_empty());
    }

    #[test]
    fn rewrites_safe_images_and_rejects_javascript_and_data_urls() {
        let html = r#"<p><img src="//12345.mitemin.net/userpageimage/viewimagebig/icode/i999/" alt="挿絵"><img src="javascript:alert(1)"><img src="data:image/png;base64,AAAA"></p>"#;
        let first = sanitize_html_to_xhtml(html, Some("https://ncode.syosetu.com/n1234ab/1/"), None);
        assert_eq!(
            first.image_urls,
            vec!["https://12345.mitemin.net/userpageimage/viewimagebig/icode/i999/".to_string()]
        );

        let mut map = HashMap::new();
        map.insert(
            "https://12345.mitemin.net/userpageimage/viewimagebig/icode/i999/".to_string(),
            "images/img_0001.jpg".to_string(),
        );
        let second =
            sanitize_html_to_xhtml(html, Some("https://ncode.syosetu.com/n1234ab/1/"), Some(&map));
        assert!(second
            .xhtml
            .contains(r#"<img src="images/img_0001.jpg" alt="挿絵" class="wn-illust" />"#));
        assert!(!second.xhtml.contains("javascript:"));
        assert!(!second.xhtml.contains("data:"));
    }

    #[test]
    fn balances_unclosed_tags_and_escapes_entities() {
        let html = "<p>A &amp; B < 5 &nbsp; —<p>二行目";
        let res = sanitize_html_to_xhtml(html, None, None);
        assert_eq!(res.xhtml, "<p>A &amp; B &lt; 5 \u{00A0} —</p><p>二行目</p>");
    }
}
