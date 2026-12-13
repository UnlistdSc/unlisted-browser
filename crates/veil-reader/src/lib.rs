//! VEIL reader mode: finds the main article in a page's HTML and returns it
//! as structured plain text (title, byline, headings, paragraphs, list items,
//! quotes, code).
//!
//! The approach follows Mozilla Readability's scoring in a reduced form:
//! the page is tokenized (html5ever's tokenizer, no DOM), boilerplate
//! subtrees are dropped (scripts, navigation, forms, hidden elements and
//! elements whose class/id say "sidebar", "comment", "footer" ...), text is
//! grouped into blocks, every paragraph scores its ancestors, and the best
//! container (plus siblings that score close to it) becomes the article.
//!
//! Limits, by design: images, video, tables' layout, links' targets and
//! inline formatting are not kept; the output is text only. Pure function:
//! no network, no allocation outside the input's size order.

use std::cell::RefCell;

use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{BufferQueue, Tag, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts};

/// Input beyond this many bytes is ignored (the tail of a huge page is
/// almost never the article, and parsing time stays bounded).
pub const MAX_INPUT: usize = 4 * 1024 * 1024;

/// Fewer characters of paragraph text than this: not an article.
const MIN_ARTICLE_CHARS: usize = 280;

/// One block of the article, in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// `level` 1..=6.
    Heading { level: u8, text: String },
    /// May contain `\n` where the page had a `<br>`.
    Paragraph(String),
    ListItem { ordered: bool, text: String },
    Quote(String),
    /// Whitespace preserved.
    Code(String),
}

impl Block {
    pub fn text(&self) -> &str {
        match self {
            Block::Heading { text, .. } | Block::ListItem { text, .. } => text,
            Block::Paragraph(t) | Block::Quote(t) | Block::Code(t) => t,
        }
    }
}

/// The extracted article.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Article {
    pub title: String,
    pub byline: Option<String>,
    pub site_name: Option<String>,
    pub blocks: Vec<Block>,
    /// Words in `blocks`, for the reading time.
    pub words: usize,
}

impl Article {
    /// Reading time at 230 words a minute, at least one minute.
    pub fn minutes(&self) -> usize {
        self.words.div_ceil(230).max(1)
    }
}

/// Extracts the article from `html`, or `None` when the page has no
/// article-like content (a search page, an app, a list of links).
pub fn extract(html: &str) -> Option<Article> {
    let mut end = html.len().min(MAX_INPUT);
    while !html.is_char_boundary(end) {
        end -= 1;
    }
    let sink = Sink(RefCell::new(Parse::default()));
    let tok = Tokenizer::new(sink, TokenizerOpts::default());
    let queue = BufferQueue::default();
    queue.push_back(StrTendril::from_slice(&html[..end]));
    let _ = tok.feed(&queue);
    tok.end();
    let parse = tok.sink.0.into_inner();
    parse.finish()
}

// ---------------------------------------------------------------- parsing

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Text flows through (a, em, span ...).
    Inline,
    /// No content, no end tag (br, img ...).
    Void,
    /// Holds text directly (p, h1, li ...): never a scoring container.
    Text,
    /// Table cell: text of a row's cells joins into one block.
    Cell,
    /// Everything else (div, section, article, body ...).
    Container,
}

fn kind_of(tag: &str) -> Kind {
    match tag {
        "a" | "abbr" | "b" | "bdi" | "bdo" | "big" | "cite" | "code" | "data" | "del" | "dfn" | "em" | "font" | "i"
        | "ins" | "kbd" | "label" | "mark" | "nobr" | "q" | "s" | "samp" | "small" | "span" | "strike" | "strong"
        | "sub" | "sup" | "time" | "tt" | "u" | "var" => Kind::Inline,
        "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta" | "param" | "source"
        | "track" | "wbr" => Kind::Void,
        "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li" | "dt" | "dd" | "pre" | "figcaption" | "caption"
        | "address" | "summary" => Kind::Text,
        "td" | "th" => Kind::Cell,
        _ => Kind::Container,
    }
}

/// Subtrees that are never article content.
fn skipped_tag(tag: &str) -> bool {
    matches!(
        tag,
        "script"
            | "style"
            | "noscript"
            | "template"
            | "svg"
            | "math"
            | "canvas"
            | "iframe"
            | "object"
            | "video"
            | "audio"
            | "picture"
            | "nav"
            | "footer"
            | "aside"
            | "form"
            | "button"
            | "select"
            | "textarea"
            | "dialog"
            | "menu"
            | "head"
            | "noembed"
            | "noframes"
            | "xmp"
    )
}

fn raw_kind(tag: &str) -> Option<TokenSinkResult<()>> {
    Some(match tag {
        "script" => TokenSinkResult::RawData(RawKind::ScriptData),
        "style" | "xmp" | "iframe" | "noembed" | "noframes" | "noscript" => TokenSinkResult::RawData(RawKind::Rawtext),
        "title" | "textarea" => TokenSinkResult::RawData(RawKind::Rcdata),
        "plaintext" => TokenSinkResult::Plaintext,
        _ => return None,
    })
}

const UNLIKELY: &[&str] = &[
    "-ad-", "ad-break", "agegate", "banner", "breadcrumb", "combx", "comment", "community", "cookie", "cover-wrap",
    "disqus", "extra", "footer", "gdpr", "header", "legends", "menu", "modal", "newsletter", "pager", "pagination",
    "popup", "promo", "related", "remark", "replies", "rss", "share", "shoutbox", "sidebar", "skyscraper", "social",
    "sponsor", "subscribe", "supplemental", "yom-remote",
];
const MAYBE: &[&str] = &["and", "article", "body", "column", "content", "main", "shadow"];
const POSITIVE: &[&str] =
    &["article", "body", "content", "entry", "hentry", "h-entry", "main", "page", "post", "text", "blog", "story"];
const NEGATIVE: &[&str] = &[
    "-ad-", "hidden", "banner", "combx", "comment", "com-", "contact", "foot", "masthead", "media", "meta", "outbrain",
    "promo", "related", "scroll", "share", "shoutbox", "sidebar", "skyscraper", "sponsor", "shopping", "tags", "tool",
    "widget", "nav", "menu",
];

fn attr<'a>(tag: &'a Tag, name: &str) -> Option<&'a str> {
    tag.attrs.iter().find(|a| &*a.name.local == name).map(|a| &*a.value)
}

/// Lowercased "class id" of an element.
fn class_id(tag: &Tag) -> String {
    let mut s = String::new();
    for name in ["class", "id"] {
        if let Some(v) = attr(tag, name) {
            s.push_str(&v.to_ascii_lowercase());
            s.push(' ');
        }
    }
    s
}

fn hidden(tag: &Tag) -> bool {
    if attr(tag, "hidden").is_some() || attr(tag, "aria-hidden").is_some_and(|v| v.eq_ignore_ascii_case("true")) {
        return true;
    }
    if let Some(style) = attr(tag, "style") {
        let s: String = style.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
        if s.contains("display:none") || s.contains("visibility:hidden") {
            return true;
        }
    }
    matches!(
        attr(tag, "role"),
        Some("menu" | "menubar" | "complementary" | "navigation" | "alert" | "alertdialog" | "dialog")
    )
}

fn unlikely(name: &str, ci: &str) -> bool {
    !matches!(name, "html" | "body" | "article" | "main")
        && UNLIKELY.iter().any(|w| ci.contains(w))
        && !MAYBE.iter().any(|w| ci.contains(w))
}

fn class_weight(ci: &str) -> i32 {
    let mut w = 0;
    if NEGATIVE.iter().any(|n| ci.contains(n)) {
        w -= 25;
    }
    if POSITIVE.iter().any(|p| ci.contains(p)) {
        w += 25;
    }
    w
}

struct Node {
    tag: String,
    parent: Option<usize>,
    weight: i32,
    /// Bytes of block text under this node, and how much of it is link text.
    text: usize,
    links: usize,
    score: f32,
}

struct Open {
    tag: String,
    node: Option<usize>,
    skip: bool,
    link: bool,
}

struct Raw {
    block: Block,
    links: usize,
    /// Not inside any text element: loose text in a div.
    anon: bool,
    /// Scoring ancestors, nearest first.
    ancestors: Vec<usize>,
}

#[derive(Default)]
struct Parse {
    nodes: Vec<Node>,
    stack: Vec<Open>,
    skip: usize,
    links: usize,
    buf: String,
    buf_links: usize,
    in_title: bool,
    title: String,
    og_title: Option<String>,
    site_name: Option<String>,
    author: Option<String>,
    byline_node: Option<usize>,
    byline_buf: String,
    byline: Option<String>,
    first_h1: Option<String>,
    blocks: Vec<Raw>,
}

struct Sink(RefCell<Parse>);

impl TokenSink for Sink {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        let mut p = self.0.borrow_mut();
        match token {
            Token::TagToken(tag) => match tag.kind {
                TagKind::StartTag => return p.start(&tag),
                TagKind::EndTag => p.end(&tag.name),
            },
            Token::CharacterTokens(t) => p.chars(&t),
            Token::EOFToken => {
                p.flush();
                while !p.stack.is_empty() {
                    p.pop();
                }
            }
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

impl Parse {
    fn in_tag(&self, tag: &str) -> bool {
        self.stack.iter().any(|o| o.tag == tag)
    }

    fn start(&mut self, tag: &Tag) -> TokenSinkResult<()> {
        let name: &str = &tag.name;
        let raw = raw_kind(name).unwrap_or(TokenSinkResult::Continue);
        let kind = kind_of(name);
        if name == "meta" {
            self.meta(tag);
            return raw;
        }
        if self.skip > 0 {
            if kind != Kind::Void && !tag.self_closing {
                self.stack.push(Open { tag: name.to_string(), node: None, skip: false, link: false });
            }
            return raw;
        }
        if name == "title" {
            if self.title.is_empty() {
                self.in_title = true;
            }
            self.stack.push(Open { tag: name.to_string(), node: None, skip: false, link: false });
            return raw;
        }
        if kind == Kind::Void {
            match name {
                "br" => self.line_break(),
                "hr" => self.flush(),
                _ => {}
            }
            return raw;
        }
        if kind != Kind::Inline {
            self.implicit_close(name);
            if kind == Kind::Cell {
                let b = self.buf.trim_end().len();
                if b > 0 {
                    self.buf.truncate(b);
                    self.buf.push_str(" · ");
                }
            } else {
                self.flush();
            }
        }
        if tag.self_closing {
            return raw;
        }
        let ci = class_id(tag);
        if skipped_tag(name) || hidden(tag) || unlikely(name, &ci) {
            self.skip += 1;
            self.stack.push(Open { tag: name.to_string(), node: None, skip: true, link: false });
            return raw;
        }
        let parent = self.stack.iter().rev().find_map(|o| o.node);
        let id = self.nodes.len();
        self.nodes.push(Node { tag: name.to_string(), parent, weight: class_weight(&ci), text: 0, links: 0, score: 0.0 });
        let link = name == "a" && attr(tag, "href").is_some();
        if link {
            self.links += 1;
        }
        if self.byline.is_none() && self.byline_node.is_none() && is_byline(tag, &ci) {
            self.byline_node = Some(id);
            self.byline_buf.clear();
        }
        self.stack.push(Open { tag: name.to_string(), node: Some(id), skip: false, link });
        raw
    }

    /// HTML's optional end tags: a new block closes an open `p`, a list
    /// item closes the previous one, a row closes the previous row.
    fn implicit_close(&mut self, name: &str) {
        let (closes, fences): (&[&str], &[&str]) = match name {
            "li" => (&["li"], &["ul", "ol", "menu"]),
            "dt" | "dd" => (&["dt", "dd"], &["dl"]),
            "tr" => (&["tr"], &["table", "tbody", "thead", "tfoot"]),
            "td" | "th" => (&["td", "th"], &["tr", "table"]),
            _ => (&[], &[]),
        };
        let mut target = None;
        for (i, o) in self.stack.iter().enumerate().rev() {
            let t = o.tag.as_str();
            if closes.contains(&t) {
                target = Some(i);
                break;
            }
            if fences.contains(&t) || closes.is_empty() {
                break;
            }
        }
        // An open `p` with only inline elements above it.
        let p = self.stack.iter().rposition(|o| kind_of(&o.tag) != Kind::Inline).filter(|&i| self.stack[i].tag == "p");
        let target = match (target, p) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if let Some(i) = target {
            self.flush();
            while self.stack.len() > i {
                self.pop();
            }
        }
    }

    fn end(&mut self, name: &str) {
        let Some(i) = self.stack.iter().rposition(|o| o.tag == name) else {
            if name == "br" && self.skip == 0 {
                self.line_break();
            }
            return;
        };
        if self.skip == 0 && kind_of(name) != Kind::Inline && kind_of(name) != Kind::Cell {
            self.flush();
        }
        while self.stack.len() > i {
            self.pop();
        }
    }

    fn pop(&mut self) {
        let Some(o) = self.stack.pop() else { return };
        if o.skip {
            self.skip -= 1;
        }
        if o.link {
            self.links = self.links.saturating_sub(1);
        }
        if o.tag == "title" {
            self.in_title = false;
        }
        if o.node.is_some() && o.node == self.byline_node {
            self.byline_node = None;
            let text = collapse(&self.byline_buf);
            if !text.is_empty() && text.chars().count() <= 100 {
                self.byline = Some(text);
            }
        }
    }

    fn meta(&mut self, tag: &Tag) {
        let Some(content) = attr(tag, "content").map(collapse).filter(|c| !c.is_empty()) else { return };
        let key = attr(tag, "property").or_else(|| attr(tag, "name")).unwrap_or("").to_ascii_lowercase();
        match key.as_str() {
            "og:title" | "twitter:title" if self.og_title.is_none() => self.og_title = Some(content),
            "og:site_name" if self.site_name.is_none() => self.site_name = Some(content),
            "author" | "article:author" if self.author.is_none() && !content.starts_with("http") => {
                self.author = Some(content)
            }
            _ => {}
        }
    }

    fn chars(&mut self, t: &str) {
        if self.skip > 0 {
            return;
        }
        if self.in_title {
            self.title.push_str(t);
            return;
        }
        if self.byline_node.is_some() {
            self.byline_buf.push_str(t);
        }
        let before = self.buf.len();
        if self.in_tag("pre") {
            self.buf.push_str(t);
        } else {
            for c in t.chars() {
                if c.is_whitespace() {
                    if !self.buf.ends_with([' ', '\n']) && !self.buf.is_empty() {
                        self.buf.push(' ');
                    }
                } else {
                    self.buf.push(c);
                }
            }
        }
        if self.links > 0 {
            self.buf_links += self.buf.len() - before;
        }
    }

    fn line_break(&mut self) {
        let b = self.buf.trim_end_matches(' ').len();
        self.buf.truncate(b);
        if !self.buf.is_empty() {
            self.buf.push('\n');
        }
    }

    /// Ends the current block of text.
    fn flush(&mut self) {
        let raw = std::mem::take(&mut self.buf);
        let links = std::mem::take(&mut self.buf_links);
        if raw.trim().is_empty() || self.skip > 0 {
            return;
        }
        let code = self.in_tag("pre");
        let text = if code {
            raw.trim_matches('\n').trim_end().to_string()
        } else {
            raw.split('\n').map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
        };
        let mut heading = None;
        let mut item = None;
        let mut anon = true;
        let mut quote = false;
        for o in self.stack.iter().rev() {
            let t = o.tag.as_str();
            if let Some(l) = t.strip_prefix('h').and_then(|d| d.parse::<u8>().ok()).filter(|l| (1..=6).contains(l))
                && heading.is_none()
                && item.is_none()
            {
                heading = Some(l);
            }
            if t == "li" && item.is_none() && heading.is_none() {
                let ordered = self
                    .stack
                    .iter()
                    .rev()
                    .skip_while(|x| x.tag != "li")
                    .find(|x| matches!(x.tag.as_str(), "ul" | "ol" | "menu"))
                    .is_some_and(|x| x.tag == "ol");
                item = Some(ordered);
            }
            if t == "blockquote" {
                quote = true;
            }
            if kind_of(t) == Kind::Text || kind_of(t) == Kind::Cell || t == "blockquote" {
                anon = false;
            }
        }
        let block = if code {
            Block::Code(text)
        } else if let Some(level) = heading {
            Block::Heading { level, text: text.replace('\n', " ") }
        } else if let Some(ordered) = item {
            Block::ListItem { ordered, text }
        } else if quote {
            Block::Quote(text)
        } else {
            Block::Paragraph(text)
        };
        if let Block::Heading { level: 1, text } = &block
            && self.first_h1.is_none()
        {
            self.first_h1 = Some(text.clone());
        }
        let len = block.text().len();
        let ancestors: Vec<usize> = self.stack.iter().rev().filter_map(|o| o.node).collect();
        for &a in &ancestors {
            self.nodes[a].text += len;
            self.nodes[a].links += links.min(len);
        }
        self.blocks.push(Raw { block, links: links.min(len), anon, ancestors });
    }

    fn finish(mut self) -> Option<Article> {
        // Score: every real paragraph gives points to its containers.
        for b in &self.blocks {
            if !matches!(b.block, Block::Paragraph(_) | Block::Quote(_) | Block::Code(_)) {
                continue;
            }
            let text = b.block.text();
            let chars = text.chars().count();
            if chars < 25 {
                continue;
            }
            let commas = text.chars().filter(|c| matches!(c, ',' | '，' | '、' | '،')).count();
            let score = 1.0 + commas as f32 + (chars / 100).min(3) as f32;
            let containers: Vec<usize> = b
                .ancestors
                .iter()
                .copied()
                .filter(|&a| matches!(kind_of(&self.nodes[a].tag), Kind::Container | Kind::Cell))
                .take(5)
                .collect();
            for (level, a) in containers.into_iter().enumerate() {
                let div = match level {
                    0 => 1.0,
                    1 => 2.0,
                    l => l as f32 * 3.0,
                };
                self.nodes[a].score += score / div;
            }
        }
        let final_score = |n: &Node| {
            let initial = match n.tag.as_str() {
                "div" => 5,
                "article" | "main" => 10,
                "pre" | "td" | "blockquote" => 3,
                "address" | "ol" | "ul" | "dl" | "dd" | "dt" | "li" | "form" => -3,
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "th" => -5,
                _ => 0,
            } + n.weight;
            let density = if n.text == 0 { 0.0 } else { n.links as f32 / n.text as f32 };
            (n.score + initial as f32) * (1.0 - density)
        };
        let scored: Vec<(usize, f32)> =
            self.nodes.iter().enumerate().filter(|(_, n)| n.score > 0.0).map(|(i, n)| (i, final_score(n))).collect();
        let &(best, best_score) = scored.iter().max_by(|a, b| a.1.total_cmp(&b.1))?;

        // Siblings that score close to the best belong to the article too
        // (pages that wrap every paragraph, or every section, in a div).
        let parent = self.nodes[best].parent;
        let threshold = (best_score * 0.2).max(10.0);
        let mut chosen = vec![best];
        if parent.is_some() {
            chosen.extend(
                scored.iter().filter(|&&(i, s)| i != best && self.nodes[i].parent == parent && s >= threshold).map(|x| x.0),
            );
        }
        let in_article = |b: &Raw| {
            if b.ancestors.iter().any(|a| chosen.contains(a)) {
                return true;
            }
            // A good paragraph directly beside the best container.
            let first_container = b.ancestors.iter().copied().find(|&a| kind_of(&self.nodes[a].tag) != Kind::Text);
            let chars = b.block.text().chars().count();
            parent.is_some()
                && first_container == parent
                && matches!(b.block, Block::Paragraph(_))
                && !b.anon
                && chars > 80
                && (b.links as f32) < 0.25 * b.block.text().len() as f32
        };

        let title = self.choose_title();
        let byline = self.byline.clone().or_else(|| self.author.clone());
        let mut blocks: Vec<Block> = Vec::new();
        let mut title_dropped = false;
        for b in self.blocks.iter().filter(|b| in_article(b)) {
            let text = b.block.text();
            let len = text.len();
            let chars = text.chars().count();
            let link_heavy = len > 0 && b.links * 10 >= len * 8 && chars < 200;
            if link_heavy && !matches!(b.block, Block::ListItem { .. } | Block::Code(_)) {
                continue;
            }
            if b.anon && chars < 25 {
                continue;
            }
            if byline.as_deref() == Some(text) || byline.as_deref().is_some_and(|by| chars < 120 && text.contains(by)) {
                continue;
            }
            if !title_dropped && matches!(b.block, Block::Heading { .. }) && same_text(text, &title) {
                title_dropped = true;
                continue;
            }
            if blocks.last() == Some(&b.block) {
                continue;
            }
            blocks.push(b.block.clone());
        }
        let body_chars: usize = blocks
            .iter()
            .filter(|b| matches!(b, Block::Paragraph(_) | Block::Quote(_) | Block::ListItem { .. }))
            .map(|b| b.text().chars().count())
            .sum();
        if body_chars < MIN_ARTICLE_CHARS {
            return None;
        }
        let words = blocks.iter().map(|b| b.text().split_whitespace().count()).sum();
        Some(Article { title, byline, site_name: self.site_name.clone(), blocks, words })
    }

    fn choose_title(&self) -> String {
        let doc = collapse(&self.title);
        let cleaned = clean_title(&doc);
        let meta = self.og_title.clone();
        if let Some(h1) = &self.first_h1 {
            let h = h1.to_lowercase();
            let fits = |t: &str| {
                let t = t.to_lowercase();
                !t.is_empty() && (t.contains(&h) || h.contains(&t))
            };
            if meta.as_deref().is_some_and(fits) || fits(&doc) {
                return h1.clone();
            }
        }
        meta.or(Some(cleaned).filter(|t| !t.is_empty())).or_else(|| self.first_h1.clone()).unwrap_or_default()
    }
}

fn is_byline(tag: &Tag, ci: &str) -> bool {
    attr(tag, "rel") == Some("author")
        || attr(tag, "itemprop").is_some_and(|v| v.contains("author"))
        || ci.contains("byline")
        || (ci.contains("author") && !ci.contains("bio"))
}

fn same_text(a: &str, b: &str) -> bool {
    !b.is_empty() && a.trim().eq_ignore_ascii_case(b.trim())
}

/// Collapses runs of whitespace to one space and trims.
fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// "Article title | Site" → "Article title", when the remaining part is
/// still a real title (three words or more).
fn clean_title(t: &str) -> String {
    for sep in [" | ", " - ", " – ", " — ", " :: ", " · ", " » "] {
        if let Some(i) = t.rfind(sep) {
            let head = t[..i].trim();
            if head.split_whitespace().count() >= 3 {
                return head.to_string();
            }
        }
    }
    t.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOREM: &str = "Rivers carve valleys over thousands of years, and the sediment they carry, sand, silt and clay, settles where the water slows down.";

    fn para(n: usize) -> String {
        (0..n).map(|i| format!("<p>{LOREM} ({i})</p>")).collect()
    }

    fn page(body: &str) -> String {
        format!("<!doctype html><html><head><title>How rivers shape land | Geo Weekly</title></head><body>{body}</body></html>")
    }

    #[test]
    fn finds_article_and_drops_boilerplate() {
        let html = page(&format!(
            r#"<header class="site-header"><a href="/">Geo Weekly</a></header>
               <nav><a href="/a">Home</a><a href="/b">Topics</a></nav>
               <div class="layout">
                 <div class="sidebar"><p>Subscribe to our newsletter for more stories like this one, every week.</p></div>
                 <article><h1>How rivers shape land</h1><p class="byline">By Ada Field</p>{}</article>
               </div>
               <script>var x = "<p>not content</p>";</script>
               <footer><p>Copyright Geo Weekly, all rights reserved, forever and ever.</p></footer>"#,
            para(4)
        ));
        let a = extract(&html).expect("article");
        assert_eq!(a.title, "How rivers shape land");
        assert_eq!(a.byline.as_deref(), Some("By Ada Field"));
        assert_eq!(a.blocks.len(), 4, "{:?}", a.blocks);
        assert!(a.blocks.iter().all(|b| matches!(b, Block::Paragraph(t) if t.starts_with("Rivers carve"))));
        assert!(a.words > 80);
        assert_eq!(a.minutes(), 1);
    }

    #[test]
    fn no_article_on_link_lists_and_short_pages() {
        let links: String = (0..40).map(|i| format!("<li><a href=\"/p{i}\">Result number {i} about rivers</a></li>")).collect();
        assert_eq!(extract(&page(&format!("<ul>{links}</ul>"))), None);
        assert_eq!(extract(&page("<p>Hello world.</p>")), None);
        assert_eq!(extract(""), None);
    }

    #[test]
    fn structure_is_kept() {
        let html = page(&format!(
            "<article>{}<h2>Sediment</h2><ul><li>Sand<li>Silt</ul><ol><li>First</li><li>Second</li></ol>\
             <blockquote><p>Water always wins.</p></blockquote><pre>let x = 1;\n    let y = 2;</pre></article>",
            para(3)
        ));
        let a = extract(&html).expect("article");
        let tail: Vec<&Block> = a.blocks.iter().skip(3).collect();
        assert_eq!(
            tail,
            vec![
                &Block::Heading { level: 2, text: "Sediment".into() },
                &Block::ListItem { ordered: false, text: "Sand".into() },
                &Block::ListItem { ordered: false, text: "Silt".into() },
                &Block::ListItem { ordered: true, text: "First".into() },
                &Block::ListItem { ordered: true, text: "Second".into() },
                &Block::Quote("Water always wins.".into()),
                &Block::Code("let x = 1;\n    let y = 2;".into()),
            ]
        );
    }

    #[test]
    fn unclosed_paragraphs_and_entities() {
        let html = page(&format!("<div class=\"post\"><p>{LOREM} &amp; more<p>{LOREM} &mdash; end<p>{LOREM}</div>"));
        let a = extract(&html).expect("article");
        assert_eq!(a.blocks.len(), 3);
        assert!(a.blocks[0].text().ends_with("& more"));
        assert!(a.blocks[1].text().ends_with("— end"));
    }

    #[test]
    fn loose_text_and_line_breaks() {
        let html = page(&format!("<div id=\"story\">{LOREM}<br>{LOREM}<br><br>{LOREM}</div>"));
        let a = extract(&html).expect("article");
        assert_eq!(a.blocks.len(), 1);
        assert_eq!(a.blocks[0].text().lines().count(), 3);
    }

    #[test]
    fn sibling_wrappers_are_joined() {
        let wrapped: String = (0..6).map(|i| format!("<div class=\"para\"><p>{LOREM} {i}</p><p>{LOREM}</p></div>")).collect();
        let html = page(&format!("<div class=\"wrap\">{wrapped}</div>"));
        let a = extract(&html).expect("article");
        assert_eq!(a.blocks.len(), 12, "{:?}", a.blocks);
    }

    #[test]
    fn hidden_content_is_skipped() {
        let html = page(&format!(
            "<article>{}<p hidden>Secret text that is hidden from everyone who reads it.</p>\
             <div style=\"display: none\"><p>Also hidden from readers, never shown at all.</p></div>\
             <p aria-hidden=\"true\">Screen readers skip this one too, hidden for real.</p></article>",
            para(3)
        ));
        let a = extract(&html).expect("article");
        assert_eq!(a.blocks.len(), 3);
    }

    #[test]
    fn title_choice() {
        assert_eq!(clean_title("How rivers shape land | Geo Weekly"), "How rivers shape land");
        assert_eq!(clean_title("Home - Site"), "Home - Site");
        let html = format!(
            "<html><head><title>Ignored | Site</title><meta property=\"og:title\" content=\"The real title\"></head>\
             <body><article><h1>Unrelated banner</h1>{}</article></body></html>",
            para(3)
        );
        let a = extract(&html).expect("article");
        assert_eq!(a.title, "The real title");
        assert_eq!(a.blocks[0], Block::Heading { level: 1, text: "Unrelated banner".into() });
    }

    #[test]
    fn link_heavy_paragraphs_are_dropped() {
        let html = page(&format!(
            "<article>{}<p><a href=\"/x\">Read more stories about rivers and lakes</a></p></article>",
            para(3)
        ));
        assert_eq!(extract(&html).expect("article").blocks.len(), 3);
    }
}
