//! Lightweight read-only Markdown renderer producing [`StyledText`] for `TextBox` views
//! (Harness chat, task previews, and docs).
//!
//! Strips raw Markdown punctuation (`#`, `**`, `` ` ``, ```` ``` ````, `---`, `> `) and applies
//! the style tags of the theme (`Tag`) as paints, keeping all text inside a normal `TextBox` so
//! motions, `/`, selection, and `<leader>q` work identically everywhere.

use wend_term::theme::Tag;

use crate::text_box::StyledText;

/// Renders `source` Markdown into `out`, appending styled text and the paints of its tags.
pub(crate) fn render(source: &str, out: &mut StyledText) {
    let mut in_code_block = false;

    for (index, raw_line) in source.lines().enumerate() {
        if index > 0 {
            out.newline();
        }

        let trimmed = raw_line.trim();
        if let Some(fence_rest) = trimmed.strip_prefix("```") {
            render_fence(&mut in_code_block, fence_rest.trim(), out);
            continue;
        }

        if in_code_block {
            out.push_styled("  │ ", Tag::Border);
            out.push_styled(raw_line, Tag::String);
            continue;
        }

        if is_horizontal_rule(trimmed) {
            out.push_styled("──────────────────────────────", Tag::Border);
            continue;
        }

        if let Some((level, heading)) = parse_heading(trimmed) {
            let color = if level <= 2 { Tag::Info } else { Tag::Function };
            out.push_styled(heading, color);
            continue;
        }

        if let Some(quoted) = trimmed.strip_prefix('>') {
            out.push_styled("│ ", Tag::Info);
            render_inline(quoted.trim_start(), Tag::LineNumber, out);
            continue;
        }

        if is_table_separator(trimmed) {
            out.push_styled("──────────────────────────────", Tag::Border);
            continue;
        }

        if trimmed.starts_with('|') && trimmed.ends_with('|') && trimmed.len() > 2 {
            render_table_row(trimmed, out);
            continue;
        }

        let indent_len = raw_line.len() - raw_line.trim_start().len();
        let indent = &raw_line[..indent_len];
        let after_indent = &raw_line[indent_len..];

        if let Some(item) = after_indent
            .strip_prefix("- ")
            .or_else(|| after_indent.strip_prefix("* "))
            .or_else(|| after_indent.strip_prefix("+ "))
        {
            out.push(indent);
            out.push_styled("• ", Tag::Info);
            render_inline(item, Tag::Plain, out);
            continue;
        }

        if let Some((number, rest)) = parse_ordered_item(after_indent) {
            out.push(indent);
            out.push_styled(number, Tag::Info);
            out.push(" ");
            render_inline(rest, Tag::Plain, out);
            continue;
        }

        out.push(indent);
        render_inline(after_indent, Tag::Plain, out);
    }
}

fn render_fence(in_code_block: &mut bool, lang: &str, out: &mut StyledText) {
    if *in_code_block {
        *in_code_block = false;
        out.push_styled("  └──────────────────────────", Tag::Border);
        return;
    }
    *in_code_block = true;
    if lang.is_empty() {
        out.push_styled("  ┌──────────────────────────", Tag::Border);
    } else {
        out.push_styled("  ┌─ ", Tag::Border);
        out.push_styled(lang, Tag::Info);
        out.push_styled(" ─────────────────", Tag::Border);
    }
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    if trimmed.len() < 3 {
        return false;
    }
    let mut chars = trimmed.chars().filter(|c| !c.is_whitespace());
    let Some(first) = chars.next() else {
        return false;
    };
    matches!(first, '-' | '*' | '_') && chars.all(|c| c == first)
}

fn parse_heading(trimmed: &str) -> Option<(usize, &str)> {
    let hashes = trimmed.bytes().take_while(|&byte| byte == b'#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = trimmed[hashes..].strip_prefix(' ')?;
    Some((hashes, rest.trim()))
}

fn is_table_separator(trimmed: &str) -> bool {
    trimmed.starts_with('|')
        && trimmed.ends_with('|')
        && trimmed.len() >= 3
        && trimmed.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
        && trimmed.contains('-')
}

fn render_table_row(trimmed: &str, out: &mut StyledText) {
    for (index, cell) in trimmed.trim_matches('|').split('|').enumerate() {
        if index > 0 {
            out.push_styled(" │ ", Tag::Border);
        }
        render_inline(cell.trim(), Tag::Plain, out);
    }
}

fn parse_ordered_item(text: &str) -> Option<(&str, &str)> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let after_digits = &text[digits..];
    let rest = after_digits.strip_prefix(". ")?;
    Some((&text[..=digits], rest))
}

fn render_inline(text: &str, base: Tag, out: &mut StyledText) {
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after_tick) = rest.strip_prefix('`')
            && let Some(end) = after_tick.find('`')
        {
            out.push_styled(&after_tick[..end], Tag::String);
            rest = &after_tick[end + 1..];
            continue;
        }
        if let Some(after_bold) = rest.strip_prefix("**")
            && let Some(end) = after_bold.find("**")
        {
            out.push_styled(&after_bold[..end], Tag::Info);
            rest = &after_bold[end + 2..];
            continue;
        }
        if let Some(after_open) = rest.strip_prefix('[')
            && let Some(close_label) = after_open.find("](")
            && let Some(close_url) = after_open[close_label + 2..].find(')')
        {
            let label = &after_open[..close_label];
            let url_start = close_label + 2;
            let url = &after_open[url_start..url_start + close_url];
            out.push_styled(label, Tag::Info);
            if !url.is_empty() {
                out.push_styled(" (", Tag::LineNumber);
                out.push_styled(url, Tag::LineNumber);
                out.push_styled(")", Tag::LineNumber);
            }
            rest = &after_open[url_start + close_url + 1..];
            continue;
        }
        if let Some(after_star) = rest.strip_prefix('*')
            && !after_star.starts_with('*')
            && !after_star.starts_with(' ')
            && let Some(end) = after_star.find('*')
            && end > 0
        {
            out.push_styled(&after_star[..end], Tag::Comment);
            rest = &after_star[end + 1..];
            continue;
        }

        let first_len = rest.chars().next().map_or(0, char::len_utf8);
        let next_special = rest[first_len..]
            .find(['`', '*', '['])
            .map_or(rest.len(), |pos| first_len + pos);
        let plain = &rest[..next_special];
        if base == Tag::Plain {
            out.push(plain);
        } else {
            out.push_styled(plain, base);
        }
        rest = &rest[next_special..];
    }
}

#[cfg(test)]
mod tests {
    use wend_text::text::{Paint, PaintSource, testing};

    use super::*;
    use crate::text_box::tests::text_box;

    /// What `styled` says once it is applied to a box: its text, and the paints that go with it.
    fn applied(styled: &mut StyledText) -> (String, Vec<Paint>) {
        let mut shown = text_box("", 80, 40);
        styled.apply(&mut shown);
        let text = shown.text();
        (
            text.buffer().rope().to_string(),
            testing::paints_of(text, PaintSource::Tint).to_vec(),
        )
    }

    #[test]
    fn strips_markdown_markers_and_applies_tags() {
        let mut styled = StyledText::new();
        render(
            "# Heading\n\n- **Bold** and `code` with [link](https://example.com)\n```rust\nlet x = 1;\n```",
            &mut styled,
        );
        let (text, paints) = applied(&mut styled);
        assert!(!text.contains("# Heading"));
        assert!(text.contains("Heading"));
        assert!(text.contains("• Bold and code with link (https://example.com)"));
        assert!(text.contains("┌─ rust"));
        assert!(text.contains("│ let x = 1;"));
        assert_ne!(paints, []);
    }

    #[test]
    fn renders_multibyte_utf8_and_unclosed_markers_without_panicking() {
        let mut styled = StyledText::new();
        render(
            "— em dash → arrow • bullet 🙂 emoji `unclosed **bold *italic [link",
            &mut styled,
        );
        assert!(
            applied(&mut styled)
                .0
                .contains("— em dash → arrow • bullet 🙂")
        );
    }

    #[test]
    fn renders_rules_blockquotes_ordered_lists_italics_and_tables() {
        let mut styled = StyledText::new();
        render(
            "---\n> quoted *text*\n1. first\n| a | b |\n|---|---|\n| 1 | 2 |",
            &mut styled,
        );
        let (text, _) = applied(&mut styled);
        assert!(text.contains("──────────────────────────────"));
        assert!(text.contains("│ quoted text"));
        assert!(text.contains("1. first"));
        assert!(text.contains("a │ b"));
        assert!(text.contains("1 │ 2"));
    }
}
