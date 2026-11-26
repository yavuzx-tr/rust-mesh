//! A small Discord-flavoured Markdown subset: **bold**, *italic*, __underline__,
//! ~~strike~~, `inline code`, ```code blocks```, > quotes, links and @mentions.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inline {
    Text(String),
    Bold(String),
    Italic(String),
    Underline(String),
    Strike(String),
    Code(String),
    Link(String),
    Mention(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Paragraph(Vec<Inline>),
    Quote(Vec<Inline>),
    Code(String),
}

pub fn parse(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(start) = rest.find("```") {
            let (before, after) = rest.split_at(start);
            push_text_blocks(before, &mut blocks);
            let after = &after[3..];
            match after.find("```") {
                Some(end) => {
                    let code = &after[..end];
                    // Drop an optional language tag on the first line.
                    let code = match code.split_once('\n') {
                        Some((first, body)) if !first.contains(' ') && first.len() < 16 => body,
                        _ => code,
                    };
                    blocks.push(Block::Code(code.trim_end_matches('\n').to_string()));
                    rest = &after[end + 3..];
                }
                None => {
                    push_text_blocks(&rest[start..], &mut blocks);
                    rest = "";
                }
            }
        } else {
            push_text_blocks(rest, &mut blocks);
            rest = "";
        }
    }
    blocks
}

fn push_text_blocks(text: &str, out: &mut Vec<Block>) {
    let text = text.trim_matches('\n');
    if text.is_empty() {
        return;
    }
    let mut para: Vec<String> = Vec::new();
    let flush = |para: &mut Vec<String>, out: &mut Vec<Block>| {
        if !para.is_empty() {
            out.push(Block::Paragraph(inline(&para.join("\n"))));
            para.clear();
        }
    };
    for line in text.lines() {
        if let Some(q) = line.strip_prefix("> ") {
            flush(&mut para, out);
            out.push(Block::Quote(inline(q)));
        } else {
            para.push(line.to_string());
        }
    }
    flush(&mut para, out);
}

/// Parse inline formatting.
pub fn inline(s: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    let take_until = |chars: &[char], from: usize, delim: &str| -> Option<(String, usize)> {
        let d: Vec<char> = delim.chars().collect();
        let mut j = from;
        while j + d.len() <= chars.len() {
            if chars[j..j + d.len()] == d[..] && j > from {
                return Some((chars[from..j].iter().collect(), j + d.len()));
            }
            j += 1;
        }
        None
    };
    while i < chars.len() {
        let rest: String = chars[i..chars.len().min(i + 8)].iter().collect();
        let mut matched = false;
        for (delim, make) in [
            ("**", Inline::Bold as fn(String) -> Inline),
            ("__", Inline::Underline as fn(String) -> Inline),
            ("~~", Inline::Strike as fn(String) -> Inline),
            ("`", Inline::Code as fn(String) -> Inline),
            ("*", Inline::Italic as fn(String) -> Inline),
        ] {
            if rest.starts_with(delim)
                && let Some((inner, next)) = take_until(&chars, i + delim.chars().count(), delim)
            {
                if !buf.is_empty() {
                    out.push(Inline::Text(std::mem::take(&mut buf)));
                }
                out.push(make(inner));
                i = next;
                matched = true;
                break;
            }
        }
        if matched {
            continue;
        }
        let at_word_start = i == 0 || chars[i - 1].is_whitespace();
        if at_word_start && (rest.starts_with("https://") || rest.starts_with("http://")) {
            let end = chars[i..].iter().position(|c| c.is_whitespace()).map(|p| i + p).unwrap_or(chars.len());
            if !buf.is_empty() {
                out.push(Inline::Text(std::mem::take(&mut buf)));
            }
            out.push(Inline::Link(chars[i..end].iter().collect()));
            i = end;
            continue;
        }
        if at_word_start && chars[i] == '@' && i + 1 < chars.len() && !chars[i + 1].is_whitespace() {
            let end = chars[i..].iter().position(|c| c.is_whitespace()).map(|p| i + p).unwrap_or(chars.len());
            if !buf.is_empty() {
                out.push(Inline::Text(std::mem::take(&mut buf)));
            }
            out.push(Inline::Mention(chars[i..end].iter().collect()));
            i = end;
            continue;
        }
        buf.push(chars[i]);
        i += 1;
    }
    if !buf.is_empty() {
        out.push(Inline::Text(buf));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_markdown() {
        let b = parse("hi **there** `x` @Ada see https://x.io\n```rust\nfn main() {}\n```\n> quoted");
        assert_eq!(b.len(), 3);
        match &b[0] {
            Block::Paragraph(v) => {
                assert!(v.contains(&Inline::Bold("there".into())));
                assert!(v.contains(&Inline::Code("x".into())));
                assert!(v.contains(&Inline::Mention("@Ada".into())));
                assert!(v.contains(&Inline::Link("https://x.io".into())));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(b[1], Block::Code("fn main() {}".into()));
        assert!(matches!(b[2], Block::Quote(_)));
        assert_eq!(inline("2 * 3 = 6"), vec![Inline::Text("2 * 3 = 6".into())]);
    }
}
