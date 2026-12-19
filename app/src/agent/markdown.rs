//! The limited Markdown subset agent answers use (server #1266): paragraphs, bullet and
//! numbered lists, fenced code, and inline **strong**, *emphasis* and `code`. A link shows its
//! text only and an image its alt text: the app never follows, fetches or opens anything an
//! agent wrote, and no HTML is ever interpreted. Everything else stays as the literal text.

/// A run of text with its inline styles.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub strong: bool,
    pub em: bool,
    pub code: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Paragraph(Vec<Span>),
    List {
        ordered: bool,
        items: Vec<Vec<Span>>,
    },
    Code(String),
}

impl Block {
    /// The block as plain text (what a screen reader hears).
    pub fn plain(&self) -> String {
        match self {
            Block::Paragraph(s) => plain(s),
            Block::List { ordered, items } => items
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    if *ordered {
                        format!("{}. {}", i + 1, plain(s))
                    } else {
                        format!("• {}", plain(s))
                    }
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Block::Code(c) => c.clone(),
        }
    }
}

pub fn plain(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

/// The whole answer as plain text, blocks separated by blank lines.
pub fn plain_text(blocks: &[Block]) -> String {
    blocks
        .iter()
        .map(Block::plain)
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn list_item(line: &str) -> Option<(bool, &str)> {
    let t = line.trim_start();
    for b in ["- ", "* ", "+ "] {
        if let Some(rest) = t.strip_prefix(b) {
            return Some((false, rest));
        }
    }
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && digits < 10 {
        let rest = &t[digits..];
        if let Some(r) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return Some((true, r));
        }
    }
    None
}

/// Parse an answer into blocks.
pub fn parse(text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut para: Vec<&str> = Vec::new();
    let mut lines = text.lines().peekable();
    let flush = |para: &mut Vec<&str>, out: &mut Vec<Block>| {
        if !para.is_empty() {
            // A line break inside a paragraph is kept as a space, as Markdown does.
            out.push(Block::Paragraph(inline(&para.join("\n"))));
            para.clear();
        }
    };
    while let Some(line) = lines.next() {
        let t = line.trim_start();
        if t.starts_with("```") {
            flush(&mut para, &mut out);
            let mut code = Vec::new();
            for l in lines.by_ref() {
                if l.trim_start().starts_with("```") {
                    break;
                }
                code.push(l);
            }
            out.push(Block::Code(code.join("\n")));
        } else if t.is_empty() {
            flush(&mut para, &mut out);
        } else if let Some((ordered, first)) = list_item(line) {
            flush(&mut para, &mut out);
            let mut items = vec![first.to_string()];
            while let Some(next) = lines.peek() {
                if next.trim().is_empty() {
                    break;
                }
                match list_item(next) {
                    Some((o, item)) if o == ordered => items.push(item.to_string()),
                    Some(_) => break,
                    // A continuation line belongs to the item above.
                    None if next.starts_with("  ") => {
                        let last = items.last_mut().expect("one item");
                        last.push(' ');
                        last.push_str(next.trim());
                    }
                    None => break,
                }
                lines.next();
            }
            out.push(Block::List {
                ordered,
                items: items.iter().map(|i| inline(i)).collect(),
            });
        } else {
            // Headings are not in the subset: their text stays, without the marks.
            let l = t.trim_start_matches('#').trim_start();
            para.push(if t.starts_with('#') { l } else { line });
        }
    }
    flush(&mut para, &mut out);
    out
}

/// Inline styles: `code`, **strong**, *em* / _em_, [link](url) → link, ![alt](src) → alt.
pub fn inline(text: &str) -> Vec<Span> {
    let chars: Vec<char> = text.replace('\n', " ").chars().collect();
    let mut spans: Vec<Span> = Vec::new();
    let mut cur = Span::default();
    let (mut strong, mut em) = (false, false);
    let mut i = 0;
    let push = |spans: &mut Vec<Span>, cur: &mut Span| {
        if !cur.text.is_empty() {
            spans.push(std::mem::take(cur));
        }
    };
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() && chars[i + 1].is_ascii_punctuation() {
            cur.text.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if c == '`'
            && let Some(end) = chars[i + 1..].iter().position(|&x| x == '`')
        {
            {
                push(&mut spans, &mut cur);
                spans.push(Span {
                    text: chars[i + 1..i + 1 + end].iter().collect(),
                    strong,
                    em,
                    code: true,
                });
                cur = Span {
                    strong,
                    em,
                    ..Span::default()
                };
                i += end + 2;
                continue;
            }
        }
        let double = i + 1 < chars.len() && chars[i + 1] == c;
        if (c == '*' || c == '_') && double {
            push(&mut spans, &mut cur);
            strong = !strong;
            cur = Span {
                strong,
                em,
                ..Span::default()
            };
            i += 2;
            continue;
        }
        if c == '*' || (c == '_' && (i == 0 || !chars[i - 1].is_alphanumeric())) || (c == '_' && em)
        {
            // A lone marker with nothing to close it stays as text.
            let closes = chars[i + 1..].contains(&c);
            if em || closes {
                push(&mut spans, &mut cur);
                em = !em;
                cur = Span {
                    strong,
                    em,
                    ..Span::default()
                };
                i += 1;
                continue;
            }
        }
        // [text](url) and ![alt](src): keep the text, drop the address.
        let image = c == '!' && i + 1 < chars.len() && chars[i + 1] == '[';
        if c == '[' || image {
            let open = if image { i + 1 } else { i };
            if let Some(close) = chars[open + 1..].iter().position(|&x| x == ']') {
                let close = open + 1 + close;
                if chars.get(close + 1) == Some(&'(')
                    && let Some(end) = chars[close + 2..].iter().position(|&x| x == ')')
                {
                    let label: String = chars[open + 1..close].iter().collect();
                    for s in inline(&label) {
                        cur.text.push_str(&s.text);
                    }
                    i = close + 2 + end + 1;
                    continue;
                }
            }
        }
        cur.text.push(c);
        i += 1;
    }
    push(&mut spans, &mut cur);
    spans
}
