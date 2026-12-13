//! Inline chat markup: **bold**, *italic* / _italic_, `code`, ~~strike~~,
//! and bare http(s) URLs. Rendering only: the wire carries the raw text.

/// How a run of text is styled.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent style flags that combine freely"
)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
}

/// One piece of a parsed message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Span {
    /// Text in one style.
    Text { text: String, style: Style },
    /// A bare URL, shown as its own text.
    Link { url: String },
}

/// The emphasis markers, tried in this order.
const MARKERS: [&str; 4] = ["**", "~~", "*", "_"];

/// Characters a URL may not end with.
const URL_TRAILING: [char; 8] = ['.', ',', ';', ':', '!', '?', ')', '\''];

/// Splits `text` into styled spans. Unmatched markers stay literal text.
///
/// # Examples
///
/// ```
/// use domain::markup::{Span, Style, parse};
///
/// let bold = Style { bold: true, ..Style::default() };
/// assert_eq!(
///     parse("**hi** there"),
///     vec![
///         Span::Text { text: "hi".into(), style: bold },
///         Span::Text { text: " there".into(), style: Style::default() },
///     ]
/// );
/// // An unmatched marker is just text.
/// assert_eq!(
///     parse("*hi"),
///     vec![Span::Text { text: "*hi".into(), style: Style::default() }]
/// );
/// ```
#[must_use]
pub fn parse(text: &str) -> Vec<Span> {
    let chars: Vec<char> = text.chars().collect();
    let mut spans = Vec::new();
    scan(&chars, Style::default(), &mut spans);
    spans
}

/// The text without markup: span texts and URLs joined.
///
/// # Examples
///
/// ```
/// use domain::markup::plain;
///
/// assert_eq!(plain("**hi** _there_ https://a.b"), "hi there https://a.b");
/// ```
#[must_use]
pub fn plain(text: &str) -> String {
    parse(text)
        .into_iter()
        .map(|span| match span {
            Span::Text { text, .. } => text,
            Span::Link { url } => url,
        })
        .collect()
}

/// Pushes `buffer` as a `Text` span in `style` if it holds anything.
fn flush(buffer: &mut String, style: Style, out: &mut Vec<Span>) {
    if !buffer.is_empty() {
        out.push(Span::Text {
            text: std::mem::take(buffer),
            style,
        });
    }
}

/// Whether `chars` has `pattern` at `at`.
fn starts_at(chars: &[char], at: usize, pattern: &str) -> bool {
    let Some(rest) = chars.get(at..) else {
        return false;
    };
    let mut rest = rest.iter();
    pattern.chars().all(|c| rest.next() == Some(&c))
}

/// The end of the URL starting at `at`, if one starts there.
fn url_end(chars: &[char], at: usize) -> Option<usize> {
    let scheme = ["https://", "http://"]
        .into_iter()
        .find(|scheme| starts_at(chars, at, scheme))?;
    if at > 0
        && !chars
            .get(at - 1)
            .is_some_and(|&c| c.is_whitespace() || c == '(')
    {
        return None;
    }
    let mut end = at;
    while chars.get(end).is_some_and(|c| !c.is_whitespace()) {
        end += 1;
    }
    while end > at
        && chars
            .get(end - 1)
            .is_some_and(|c| URL_TRAILING.contains(c) || *c == '"')
    {
        end -= 1;
    }
    (end - at > scheme.len()).then_some(end)
}

/// The index of the closing marker for an opener at `at`, if both are valid.
fn emphasis_close(chars: &[char], at: usize, marker: &str) -> Option<usize> {
    let len = marker.chars().count();
    let underscore = marker == "_";
    if !starts_at(chars, at, marker) {
        return None;
    }
    if chars.get(at + len).is_none_or(|c| c.is_whitespace()) {
        return None;
    }
    if underscore && at > 0 && chars.get(at - 1).is_some_and(|c| c.is_alphanumeric()) {
        return None;
    }
    (at + len + 1..chars.len()).find(|&k| {
        starts_at(chars, k, marker)
            && chars.get(k - 1).is_some_and(|c| !c.is_whitespace())
            && (!underscore || !chars.get(k + len).is_some_and(|c| c.is_alphanumeric()))
    })
}

fn scan(chars: &[char], style: Style, out: &mut Vec<Span>) {
    let mut buffer = String::new();
    let mut i = 0;
    while let Some(&c) = chars.get(i) {
        // 1. Escape.
        if c == '\\'
            && let Some(&next) = chars.get(i + 1)
            && matches!(next, '*' | '_' | '~' | '`' | '\\')
        {
            buffer.push(next);
            i += 2;
            continue;
        }
        // 2. Code.
        if c == '`'
            && let Some(j) = (i + 2..chars.len()).find(|&j| chars.get(j) == Some(&'`'))
        {
            flush(&mut buffer, style, out);
            out.push(Span::Text {
                text: chars[i + 1..j].iter().collect(),
                style: Style {
                    code: true,
                    ..style
                },
            });
            i = j + 1;
            continue;
        }
        // 3. URL.
        if let Some(end) = url_end(chars, i) {
            flush(&mut buffer, style, out);
            out.push(Span::Link {
                url: chars[i..end].iter().collect(),
            });
            i = end;
            continue;
        }
        // 4. Emphasis.
        let emphasis = MARKERS
            .into_iter()
            .find_map(|marker| emphasis_close(chars, i, marker).map(|k| (marker, k)));
        if let Some((marker, k)) = emphasis {
            let len = marker.chars().count();
            let inner = Style {
                bold: style.bold || marker == "**",
                strike: style.strike || marker == "~~",
                italic: style.italic || marker == "*" || marker == "_",
                ..style
            };
            flush(&mut buffer, style, out);
            scan(&chars[i + len..k], inner, out);
            i = k + len;
            continue;
        }
        // 5. Otherwise literal.
        buffer.push(c);
        i += 1;
    }
    flush(&mut buffer, style, out);
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Style = Style {
        bold: false,
        italic: false,
        strike: false,
        code: false,
    };

    fn t(text: &str, style: Style) -> Span {
        Span::Text {
            text: text.to_owned(),
            style,
        }
    }

    fn l(url: &str) -> Span {
        Span::Link {
            url: url.to_owned(),
        }
    }

    #[test]
    fn spans() {
        let bold = Style { bold: true, ..NONE };
        let italic = Style {
            italic: true,
            ..NONE
        };
        let strike = Style {
            strike: true,
            ..NONE
        };
        let code = Style { code: true, ..NONE };
        let both = Style {
            bold: true,
            italic: true,
            ..NONE
        };
        let rows: Vec<(&str, Vec<Span>)> = vec![
            ("plain", vec![t("plain", NONE)]),
            ("**bold** text", vec![t("bold", bold), t(" text", NONE)]),
            (
                "a *it* b",
                vec![t("a ", NONE), t("it", italic), t(" b", NONE)],
            ),
            ("_it_", vec![t("it", italic)]),
            ("snake_case_name", vec![t("snake_case_name", NONE)]),
            ("~~gone~~", vec![t("gone", strike)]),
            ("`a*b*`", vec![t("a*b*", code)]),
            (
                "**a *b* c**",
                vec![t("a ", bold), t("b", both), t(" c", bold)],
            ),
            ("2 * 3 * 4", vec![t("2 * 3 * 4", NONE)]),
            ("**", vec![t("**", NONE)]),
            ("*a", vec![t("*a", NONE)]),
            ("`unclosed", vec![t("`unclosed", NONE)]),
            ("\\*not\\*", vec![t("*not*", NONE)]),
            (
                "see https://example.com/x.",
                vec![t("see ", NONE), l("https://example.com/x"), t(".", NONE)],
            ),
            (
                "(https://a.b/c)",
                vec![t("(", NONE), l("https://a.b/c"), t(")", NONE)],
            ),
            (
                "**x** **y**",
                vec![t("x", bold), t(" ", NONE), t("y", bold)],
            ),
        ];
        for (input, want) in rows {
            assert_eq!(parse(input), want, "{input:?}");
        }
    }
}
