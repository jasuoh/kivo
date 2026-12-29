//! Reader mode: the article of a page (`article.js`) as a page of our own. The text is data from an
//! untrusted page; [`Article::html`] alone decides what is markup.

use base64::Engine as _;
use serde_json::Value;

use crate::policy;

const STYLE: &str = include_str!("reader.css");
/// Deeper elements are more than any article needs; `article.js` stops at 40.
const DEEPEST: usize = 100;
/// Chromium loads no longer URL.
const MAX_URL: usize = 2 * 1024 * 1024 - 1;
const MAX_LINE: usize = 300;

/// The elements an article may have. All but `a` come without attributes.
const ELEMENTS: &[&str] = &[
    "a",
    "abbr",
    "b",
    "blockquote",
    "br",
    "caption",
    "cite",
    "code",
    "dd",
    "del",
    "dl",
    "dt",
    "em",
    "figcaption",
    "figure",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "i",
    "ins",
    "kbd",
    "li",
    "mark",
    "ol",
    "p",
    "pre",
    "q",
    "s",
    "samp",
    "small",
    "strong",
    "sub",
    "sup",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "u",
    "ul",
];

/// The colors of the reader, as `#rrggbb`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReaderColors {
    pub ground: String,
    pub ink: String,
    pub ink_2: String,
    pub ink_3: String,
    pub line: String,
}

/// The text of a page, without what is around it.
#[derive(Clone, Debug, PartialEq)]
pub struct Article {
    title: String,
    byline: String,
    lang: String,
    rtl: bool,
    /// Longer than what `article.js` reads.
    cut: bool,
    body: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
enum Node {
    Text(String),
    Element {
        name: &'static str,
        /// Only of `a`, only `http:` and `https:`.
        href: Option<String>,
        children: Vec<Node>,
    },
}

impl Article {
    /// Reads the answer of `article.js`; `None` for anything it does not write, or an empty article.
    pub(crate) fn parse(value: &Value) -> Option<Article> {
        let line = |name: &str| Some(policy::plain_text(value.get(name)?.as_str()?, MAX_LINE));
        let body = nodes(value.get("body")?.as_array()?, 0)?;
        let lang = line("lang")?;
        let is_lang =
            lang.len() <= 35 && lang.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        (!body.is_empty()).then_some(Article {
            title: line("title")?,
            byline: line("byline")?,
            lang: if is_lang { lang } else { String::new() },
            rtl: value.get("rtl")?.as_bool()?,
            cut: value.get("cut")?.as_bool()?,
            body,
        })
    }

    /// The page as a URL; `None` if it is too long for one. `site` is the host the text is from.
    pub(crate) fn url(&self, site: &str, colors: &ReaderColors) -> Option<String> {
        let page = base64::engine::general_purpose::STANDARD.encode(self.html(site, colors));
        let url = format!("data:text/html;charset=utf-8;base64,{page}");
        (url.len() <= MAX_URL).then_some(url)
    }

    fn html(&self, site: &str, colors: &ReaderColors) -> String {
        let mut body = String::new();
        for node in &self.body {
            node.write(&mut body);
        }
        let byline = match self.byline.as_str() {
            "" => String::new(),
            byline => format!("<p>{}</p>", escape(byline)),
        };
        let cut = match self.cut {
            true => {
                "<p class=\"cut\">This is a very long page. The rest is on the page itself.</p>"
            }
            false => "",
        };
        let ReaderColors {
            ground,
            ink,
            ink_2,
            ink_3,
            line,
        } = colors;
        format!(
            "<!doctype html><html lang=\"{lang}\" dir=\"{dir}\"><head><meta charset=\"utf-8\">\
             <meta http-equiv=\"Content-Security-Policy\" \
             content=\"default-src 'none'; style-src 'unsafe-inline'\"><title>{title}</title>\
             <style>:root {{ --ground: {ground}; --ink: {ink}; --ink-2: {ink_2}; --ink-3: {ink_3}; \
             --line: {line}; }} {STYLE}</style></head>\
             <body><main><header><p>{site}</p><h1>{title}</h1>{byline}</header>{body}{cut}</main></body></html>",
            lang = self.lang,
            dir = if self.rtl { "rtl" } else { "ltr" },
            title = escape(&self.title),
            site = escape(site),
        )
    }
}

fn nodes(values: &[Value], depth: usize) -> Option<Vec<Node>> {
    values
        .iter()
        .map(|value| Node::parse(value, depth))
        .collect()
}

impl Node {
    fn parse(value: &Value, depth: usize) -> Option<Node> {
        if let Some(text) = value.as_str() {
            return Some(Node::Text(text.to_owned()));
        }
        let [name, attributes, children @ ..] = value.as_array()?.as_slice() else {
            return None;
        };
        let name = name.as_str()?;
        let name = ELEMENTS.iter().copied().find(|known| *known == name)?;
        let href = attributes.get("href").and_then(Value::as_str);
        Some(Node::Element {
            name,
            href: href.filter(|_| name == "a").and_then(policy::page_url),
            children: if depth < DEEPEST {
                nodes(children, depth + 1)?
            } else {
                return None;
            },
        })
    }

    fn write(&self, out: &mut String) {
        match self {
            Node::Text(text) => out.push_str(&escape(text)),
            Node::Element {
                name,
                href,
                children,
            } => {
                out.push('<');
                out.push_str(name);
                if let Some(href) = href {
                    out.push_str(" href=\"");
                    out.push_str(&escape(href));
                    out.push('"');
                }
                out.push('>');
                if matches!(*name, "br" | "hr") {
                    return;
                }
                for child in children {
                    child.write(out);
                }
                out.push_str("</");
                out.push_str(name);
                out.push('>');
            }
        }
    }
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn colors() -> ReaderColors {
        let color = |c: &str| c.to_owned();
        ReaderColors {
            ground: color("#fbfafd"),
            ink: color("#1d1b24"),
            ink_2: color("#3f3c4a"),
            ink_3: color("#5b5868"),
            line: color("#dddddd"),
        }
    }

    fn article(body: Value) -> Option<Article> {
        Article::parse(&json!({
            "title": "A <b>title</b>", "byline": "", "lang": "de-DE", "rtl": false, "cut": false,
            "body": body,
        }))
    }

    fn body(value: Value) -> String {
        let html = article(value).unwrap().html("site.example", &colors());
        let (_, rest) = html.split_once("</header>").unwrap();
        rest.split_once("</main>").unwrap().0.to_owned()
    }

    #[test]
    fn text_is_never_markup() {
        assert_eq!(
            body(json!([[
                "p",
                {},
                "<script>alert(1)</script> & \"so\" 'on'"
            ]])),
            "<p>&lt;script&gt;alert(1)&lt;/script&gt; &amp; &quot;so&quot; &#39;on&#39;</p>"
        );
        let html = article(json!([["p", {}, "x"]]))
            .unwrap()
            .html("a\"<i>.example", &colors());
        assert!(html.contains("<title>A &lt;b&gt;title&lt;/b&gt;</title>"));
        assert!(html.contains("<h1>A &lt;b&gt;title&lt;/b&gt;</h1>"));
        assert!(html.contains("a&quot;&lt;i&gt;.example"));
    }

    #[test]
    fn only_known_elements_and_no_attributes() {
        assert_eq!(
            body(
                json!([["p", { "onclick": "x()", "href": "https://a.example/" }, "a", ["br", {}],
                ["em", { "style": "x" }, "b"]]])
            ),
            "<p>a<br><em>b</em></p>"
        );
        for bad in ["script", "img", "iframe", "P", "p onclick=x", "style", ""] {
            assert_eq!(article(json!([[bad, {}, "x"]])), None, "{bad}");
        }
        for bad in [
            json!([5]),
            json!([[]]),
            json!([["p"]]),
            json!([["p", {}, null]]),
            json!("x"),
        ] {
            assert_eq!(article(bad.clone()), None, "{bad}");
        }
        assert_eq!(article(json!([])), None, "nothing to read");
    }

    #[test]
    fn links_lead_to_web_pages_only() {
        assert_eq!(
            body(json!([["p", {}, ["a", { "href": "https://a.example/?a=1&b=\"2\"" }, "x"]]])),
            "<p><a href=\"https://a.example/?a=1&amp;b=&quot;2&quot;\">x</a></p>"
        );
        for target in [
            "javascript:alert(1)",
            "data:text/html,x",
            "file:///etc/passwd",
            "/x",
            "",
        ] {
            let link = json!([["p", {}, ["a", { "href": target }, "x"]]]);
            assert_eq!(body(link), "<p><a>x</a></p>", "{target}");
        }
    }

    #[test]
    fn a_deep_article_is_refused() {
        let mut node = json!("x");
        for _ in 0..DEEPEST + 1 {
            node = json!(["blockquote", {}, node]);
        }
        assert_eq!(article(json!([node])), None);
    }

    #[test]
    fn the_page_names_its_language_and_direction() {
        let page = |lang: &str, rtl: bool| {
            let value = json!({ "title": "t", "byline": "  A.\u{202e}\n Writer ", "lang": lang,
                "rtl": rtl, "cut": true, "body": [["p", {}, "x"]] });
            Article::parse(&value).unwrap().html("s", &colors())
        };
        assert!(page("de-DE", false).contains("<html lang=\"de-DE\" dir=\"ltr\">"));
        assert!(page("ar", true).contains("<html lang=\"ar\" dir=\"rtl\">"));
        assert!(page("\"><script>", false).contains("<html lang=\"\" dir=\"ltr\">"));
        assert!(page("en", false).contains("A. Writer"));
        assert!(page("en", false).contains("The rest is on the page itself."));
    }

    #[test]
    fn nothing_loads_and_nothing_runs() {
        let html = article(json!([["p", {}, "x"]]))
            .unwrap()
            .html("s", &colors());
        let policy = "<meta http-equiv=\"Content-Security-Policy\" \
                      content=\"default-src 'none'; style-src 'unsafe-inline'\">";
        let (head, _) = html.split_once("<style>").unwrap();
        assert!(head.contains(policy), "before the style");
        assert!(!html.contains("url(") && !html.contains("@import"));
    }

    #[test]
    fn the_url_holds_the_page_or_nothing() {
        let short = article(json!([["p", {}, "x"]])).unwrap();
        let url = short.url("s", &colors()).unwrap();
        let data = url
            .strip_prefix("data:text/html;charset=utf-8;base64,")
            .unwrap();
        let page = base64::engine::general_purpose::STANDARD
            .decode(data)
            .unwrap();
        assert_eq!(String::from_utf8(page).unwrap(), short.html("s", &colors()));
        let long = article(json!([["p", {}, "x".repeat(MAX_URL)]])).unwrap();
        assert_eq!(long.url("s", &colors()), None);
    }
}
