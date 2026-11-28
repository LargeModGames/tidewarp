//! Tokenizer for the EEL expression language.

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Token {
    Num(f64),
    /// A variable or function name, lowercased.
    Ident(String),
    Op(&'static str),
    /// Text that is no token, with the reason; the parser reports it as an error.
    Bad(&'static str),
}

/// Operators, longest first so that `===` wins over `==` and `=`.
const OPERATORS: [&str; 39] = [
    "===", "!==", "<<", ">>", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "*=", "/=", "%=",
    "^=", "|=", "&=", "~=", "+", "-", "*", "/", "%", "^", "|", "&", "~", "!", "=", "<", ">", "?",
    ":", ";", ",", "(", ")", "[",
];

pub(crate) fn tokenize(source: &str) -> Vec<(Token, usize)> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if source[i..].starts_with("//") || source[i..].starts_with("\\\\") {
            i = source[i..].find('\n').map_or(bytes.len(), |n| i + n);
        } else if source[i..].starts_with("/*") {
            i = source[i + 2..]
                .find("*/")
                .map_or(bytes.len(), |n| i + 2 + n + 2);
        } else if c.is_ascii_digit() || c == b'.' {
            let (value, len) = number(&source[i..]);
            tokens.push((Token::Num(value), i));
            i += len;
            // A C suffix after a number, as in `0.99l` or `2e3f`, is a slip and is skipped.
            if matches!(bytes.get(i), Some(b'f' | b'F' | b'l' | b'L'))
                && !bytes
                    .get(i + 1)
                    .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
            {
                i += 1;
            }
        } else if c == b'$' {
            let (token, len) = dollar(&source[i..])
                .map_or((Token::Bad("unknown $ constant"), 1), |(v, len)| {
                    (Token::Num(v), len)
                });
            tokens.push((token, i));
            i += len;
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
            {
                i += 1;
            }
            tokens.push((Token::Ident(source[start..i].to_ascii_lowercase()), start));
        } else if c == b']' {
            tokens.push((Token::Op("]"), i));
            i += 1;
        } else if let Some(op) = OPERATORS.iter().find(|op| source[i..].starts_with(**op)) {
            tokens.push((Token::Op(op), i));
            i += op.len();
        } else {
            tokens.push((Token::Bad("unexpected character"), i));
            i += source[i..].chars().next().map_or(1, char::len_utf8);
        }
    }
    tokens
}

/// Reads a decimal or `0x` hexadecimal number and returns it with its length; a lone `.` is 0.
fn number(text: &str) -> (f64, usize) {
    let bytes = text.as_bytes();
    if text.starts_with("0x") || text.starts_with("0X") {
        let len = 2 + text[2..].bytes().take_while(u8::is_ascii_hexdigit).count();
        let value = u64::from_str_radix(&text[2..len], 16).map_or(0.0, |v| v as f64);
        return (value, len);
    }
    // The token runs over all digits and dots; like a C atof, "1.2.3" reads as 1.2.
    let run = text
        .bytes()
        .take_while(|b| b.is_ascii_digit() || *b == b'.')
        .count();
    let mut end = 0;
    let mut seen_dot = false;
    for b in bytes[..run].iter() {
        if *b == b'.' {
            if seen_dot {
                break;
            }
            seen_dot = true;
        }
        end += 1;
    }
    let mut len = run;
    if end == run && matches!(bytes.get(len), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(len + 1), Some(b'+' | b'-')));
        if bytes.get(len + 1 + sign).is_some_and(u8::is_ascii_digit) {
            len += 1 + sign;
            len += text[len..].bytes().take_while(u8::is_ascii_digit).count();
            end = len;
        }
    }
    let value: f64 = text[..end].parse().unwrap_or(0.0);
    (if value.is_finite() { value } else { 0.0 }, len)
}

/// Reads `$pi`, `$e`, `$phi`, `$x1F` or `$'c'`.
fn dollar(text: &str) -> Option<(f64, usize)> {
    let bytes = text.as_bytes();
    let starts = |prefix: &str| {
        bytes
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
    };
    for (name, value) in [
        ("$pi", std::f64::consts::PI),
        ("$phi", 1.618_033_988_749_895),
        ("$e", std::f64::consts::E),
    ] {
        let after = bytes.get(name.len());
        if starts(name) && !after.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_') {
            return Some((value, name.len()));
        }
    }
    if starts("$x") {
        let digits = text[2..].bytes().take_while(u8::is_ascii_hexdigit).count();
        if digits > 0 {
            return Some((
                u64::from_str_radix(&text[2..2 + digits], 16).ok()? as f64,
                2 + digits,
            ));
        }
    }
    if bytes.get(1) == Some(&b'\'') && bytes.get(3) == Some(&b'\'') {
        return Some((f64::from(bytes[2]), 4));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(source: &str) -> Vec<Token> {
        tokenize(source).into_iter().map(|(t, _)| t).collect()
    }

    #[test]
    fn reads_numbers_names_and_operators() {
        assert_eq!(
            kinds("Zoom = zoom+.5*1e2;"),
            vec![
                Token::Ident("zoom".into()),
                Token::Op("="),
                Token::Ident("zoom".into()),
                Token::Op("+"),
                Token::Num(0.5),
                Token::Op("*"),
                Token::Num(100.0),
                Token::Op(";"),
            ]
        );
    }

    #[test]
    fn longest_operator_wins() {
        assert_eq!(
            kinds("a===b"),
            vec![
                Token::Ident("a".into()),
                Token::Op("==="),
                Token::Ident("b".into())
            ]
        );
        assert_eq!(
            kinds("a<=b"),
            vec![
                Token::Ident("a".into()),
                Token::Op("<="),
                Token::Ident("b".into())
            ]
        );
    }

    #[test]
    fn comments_are_skipped() {
        assert_eq!(
            kinds("a // note\n/* block\n */ b"),
            vec![Token::Ident("a".into()), Token::Ident("b".into())]
        );
        assert_eq!(kinds("a /* never closed"), vec![Token::Ident("a".into())]);
    }

    #[test]
    fn reads_dollar_constants_and_hex() {
        assert_eq!(kinds("$PI"), vec![Token::Num(std::f64::consts::PI)]);
        assert_eq!(
            kinds("$x1f 0x10 $'A'"),
            vec![Token::Num(31.0), Token::Num(16.0), Token::Num(65.0)]
        );
    }

    #[test]
    fn number_with_two_dots_reads_like_atof() {
        assert_eq!(kinds("1.2.3"), vec![Token::Num(1.2)]);
    }

    #[test]
    fn huge_numbers_become_zero_not_infinity() {
        assert_eq!(kinds("1e999"), vec![Token::Num(0.0)]);
        assert_eq!(kinds("2.5e2"), vec![Token::Num(250.0)]);
    }

    #[test]
    fn pathological_input_tokenizes_in_linear_time() {
        let start = std::time::Instant::now();
        assert_eq!(tokenize(&"$pi+".repeat(200_000)).len(), 400_000);
        assert_eq!(tokenize(&format!("1{}", ".".repeat(400_000))).len(), 1);
        assert!(start.elapsed().as_secs() < 5);
    }

    #[test]
    fn unknown_characters_become_bad_tokens() {
        assert_eq!(kinds("a # b")[1], Token::Bad("unexpected character"));
        assert_eq!(kinds("$zz")[0], Token::Bad("unknown $ constant"));
        assert_eq!(
            kinds("\u{e9}1"),
            vec![Token::Bad("unexpected character"), Token::Num(1.0)]
        );
    }

    #[test]
    fn a_lone_dot_reads_as_zero() {
        assert_eq!(
            kinds("a+.+1"),
            vec![
                Token::Ident("a".into()),
                Token::Op("+"),
                Token::Num(0.0),
                Token::Op("+"),
                Token::Num(1.0)
            ]
        );
        assert_eq!(
            kinds(".-53"),
            vec![Token::Num(0.0), Token::Op("-"), Token::Num(53.0)]
        );
    }

    #[test]
    fn a_c_suffix_after_a_number_is_ignored_but_other_letters_are_not() {
        assert_eq!(
            kinds("0.99l,2e3f"),
            vec![Token::Num(0.99), Token::Op(","), Token::Num(2000.0)]
        );
        assert_eq!(
            kinds("2c 2fx"),
            vec![
                Token::Num(2.0),
                Token::Ident("c".into()),
                Token::Num(2.0),
                Token::Ident("fx".into())
            ]
        );
    }

    #[test]
    fn a_double_backslash_starts_a_line_comment() {
        assert_eq!(
            kinds("a \\\\b=sin(b);\nc"),
            vec![Token::Ident("a".into()), Token::Ident("c".into())]
        );
    }
}
