// SPDX-FileCopyrightText: 2026-Present cornball.ai
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Recover basic formatting from an audio caption without rendering HTML.
//! Keep the ordinary body if the words or link destinations disagree.
use matrix_sdk::ruma::html::{Html, NodeRef};
use serde_json::Value;

#[derive(Default)]
struct Caption {
    plain: String,
    markdown: String,
}

impl Caption {
    fn push(&mut self, text: &str) {
        self.markdown.push_str(text);
        self.plain.push_str(text);
    }

    fn append(&mut self, node: NodeRef, depth: usize) -> Option<()> {
        if depth > 8 {
            return None;
        }
        if let Some(text) = node.as_text() {
            self.push(&text.borrow());
            return Some(());
        }
        let element = node.as_element()?;
        let tag = element.name.local.as_ref();
        let (open, close) = match tag {
            "h1" => ("# ", "\n\n"),
            "h2" => ("## ", "\n\n"),
            "h3" => ("### ", "\n\n"),
            "h4" => ("#### ", "\n\n"),
            "h5" => ("##### ", "\n\n"),
            "h6" => ("###### ", "\n\n"),
            "p" => ("", "\n\n"),
            "ul" | "br" => ("", "\n"),
            "li" => {
                self.plain.push_str("- ");
                ("- ", "\n")
            }
            "b" | "strong" => ("**", "**"),
            "i" | "em" => ("*", "*"),
            "code" => ("`", "`"),
            "a" => return self.link(node),
            _ => return None,
        };
        self.markdown.push_str(open);
        for child in node.children() {
            self.append(child, depth + 1)?;
        }
        self.markdown.push_str(close);
        if close.starts_with('\n') {
            self.plain.push(' ');
        }
        Some(())
    }

    fn link(&mut self, node: NodeRef) -> Option<()> {
        let attrs = node.as_element()?.attrs.borrow();
        let href = &attrs
            .iter()
            .find(|a| a.name.local.as_ref() == "href")?
            .value;
        let mut children = node.children();
        let child = children.next()?;
        let label = child.as_text()?.borrow();
        if children.next().is_some()
            || label.contains(['[', ']', '\\', '\n'])
            || !href.starts_with("https://")
            || !href
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"./_?#%+=:~@,-".contains(&b))
        {
            return None;
        }
        let url = matrix_sdk::reqwest::Url::parse(href).ok()?;
        if !url.username().is_empty() || url.password().is_some() {
            return None;
        }
        self.plain.push_str(&format!("{label} {href}"));
        self.markdown.push_str(&format!("[{label}]({href})"));
        Some(())
    }
}

fn rich_text(content: &Value) -> Option<&str> {
    if content["format"] == "org.matrix.custom.html" {
        return content["formatted_body"].as_str();
    }
    // A media caption can carry alternate representations without changing
    // the plain body used by players that only support text captions.
    content["org.matrix.msc1767.caption"]["org.matrix.msc1767.text"]
        .as_array()?
        .iter()
        .find(|part| part["mimetype"] == "text/html")?["body"]
        .as_str()
}

pub(super) fn markdown(content: &Value, body: &str) -> Option<String> {
    if content["msgtype"] != "m.audio" {
        return None;
    }
    let html = rich_text(content)?;
    if html.len() > 16_384 || html.matches('<').count() > 512 {
        return None;
    }
    let mut caption = Caption::default();
    for node in Html::parse(html).children() {
        caption.append(node, 0)?;
    }
    let text = caption.markdown.trim();
    if text.is_empty()
        || text.chars().count() > 6000
        || !caption.plain.split_whitespace().eq(body.split_whitespace())
    {
        return None;
    }
    Some(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn audio(html: &str) -> Value {
        json!({"msgtype":"m.audio","format":"org.matrix.custom.html","formatted_body":html})
    }

    #[test]
    fn reads_a_rich_media_caption_without_a_formatted_fallback() {
        let content = json!({"msgtype":"m.audio", "body":"News",
        "org.matrix.msc1767.caption":{"org.matrix.msc1767.text":[
            {"mimetype":"text/plain", "body":"News"},
            {"mimetype":"text/html", "body":"<h1>News</h1>"}
        ]}});
        assert_eq!(markdown(&content, "News").as_deref(), Some("# News"));
        assert!(markdown(&content, "Another message").is_none());
    }

    #[test]
    fn keeps_headings_and_links_in_a_plain_text_compatible_caption() {
        let content = audio(concat!(
            "<h1>News</h1><p><strong>Projects</strong></p>",
            "<ul><li><a href=\"https://example.org/pr/4\">Example</a> · A &amp; B</li></ul>",
            "<p>Presenter: Welcome</p>",
        ));
        let body = "News\nProjects\n- Example https://example.org/pr/4 · A & B\nPresenter: Welcome";
        assert_eq!(
            markdown(&content, body).as_deref(),
            Some(concat!(
                "# News\n\n**Projects**\n\n- [Example](https://example.org/pr/4) · A & B\n\n",
                "Presenter: Welcome"
            ))
        );
    }

    #[test]
    fn falls_back_on_mismatched_unsafe_or_oversized_html() {
        for html in [
            "<strong>Different</strong>",
            "<img src='https://example.org'>Hello",
            "<script>Hello</script>",
            "<a href='https://example.org'>Hello</a>",
            &format!("{}Hello", "<br>".repeat(513)),
            &format!("{}Hello{}", "<b>".repeat(10), "</b>".repeat(10)),
        ] {
            assert!(markdown(&audio(html), "Hello").is_none());
        }
        for url in [
            "http://example.org",
            "https://user@example.org",
            "javascript:alert(0)",
        ] {
            let html = format!("<a href='{url}'>Hello</a>");
            assert!(markdown(&audio(&html), &format!("Hello {url}")).is_none());
        }
        let mut text = audio("<strong>Hello</strong>");
        assert_eq!(
            markdown(
                &audio("<h4>More</h4><ul><li><em>Testing</em></li></ul>"),
                "More\n- Testing"
            )
            .as_deref(),
            Some("#### More\n\n- *Testing*")
        );
        text["msgtype"] = json!("m.text");
        assert!(markdown(&text, "Hello").is_none());
    }
}
