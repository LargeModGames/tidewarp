//! Tokenizer for the EEL expression language.

use super::EelError;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Token {
    Num(f64),
    /// A variable or function name, lowercased.
    Ident(String),
    Op(&'static str),
}

/// Operators, longest first so that `===` wins over `==` and `=`.
const OPERATORS: [&str; 39] = [
    "===", "!==", "<<", ">>", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "*=", "/=", "%=",
    "^=", "|=", "&=", "~=", "+", "-", "*", "/", "%", "^", "|", "&", "~", "!", "=", "<", ">", "?",
    ":", ";", ",", "(", ")", "[",
];

pub(crate) fn tokenize(source: &str) -> Result<Vec<(Token, usize)>, EelError> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if source[i..].starts_with("//") {
            i = source[i..].find('\n').map_or(bytes.len(), |n| i + n);
        } else if source[i..].starts_with("/*") {
            i = source[i + 2..]
                .find("*/")
                .map_or(bytes.len(), |n| i + 2 + n + 2);
        } else if c.is_ascii_digit()
            || (c == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            let (value, len) = number(&source[i..]);
            tokens.push((Token::Num(value), i));
            i += len;
        } else if c == b'$' {
            let (value, len) =
                dollar(&source[i..]).ok_or_else(|| EelError::new("unknown $ constant", i))?;
            tokens.push((Token::Num(value), i));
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
            return Err(EelError::new("unexpected character", i));
        }
    }
    Ok(tokens)
}

/// Reads a decimal or `0x` hexadecimal number and returns it with its length.
fn number(text: &str) -> (f64, usize) {
    let bytes = text.as_bytes();
    if text.starts_with("0x") || text.starts_with("0X") {
        let len = 2 + text[2..].bytes().take_while(u8::is_ascii_hexdigit).count();
        let value = u64::from_str_radix(&text[2..len], 16).map_or(0.0, |v| v as f64);
        return (value, len);
    }
    let mut len = text
        .bytes()
        .take_while(|b| b.is_ascii_digit() || *b == b'.')
        .count();
    if matches!(bytes.get(len), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(len + 1), Some(b'+' | b'-')));
        if bytes.get(len + 1 + sign).is_some_and(u8::is_ascii_digit) {
            len += 1 + sign;
            len += text[len..].bytes().take_while(u8::is_ascii_digit).count();
        }
    }
    // "1.2.3" style input parses up to the second dot, like a C atof.
    let mut end = len;
    while end > 0 && text[..end].parse::<f64>().is_err() {
        end -= 1;
    }
    (text[..end].parse().unwrap_or(0.0), len)
}

/// Reads `$pi`, `$e`, `$phi`, `$x1F` or `$'c'`.
fn dollar(text: &str) -> Option<(f64, usize)> {
    let lower = text.to_ascii_lowercase();
    for (name, value) in [
        ("$pi", std::f64::consts::PI),
        ("$phi", 1.618_033_988_749_895),
        ("$e", std::f64::consts::E),
    ] {
        let after = lower.as_bytes().get(name.len());
        if lower.starts_with(name)
            && !after.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
        {
            return Some((value, name.len()));
        }
    }
    if let Some(hex) = lower.strip_prefix("$x") {
        let digits = hex.bytes().take_while(u8::is_ascii_hexdigit).count();
        if digits > 0 {
            return Some((
                u64::from_str_radix(&hex[..digits], 16).ok()? as f64,
                2 + digits,
            ));
        }
    }
    let bytes = text.as_bytes();
    if bytes.get(1) == Some(&b'\'') && bytes.get(3) == Some(&b'\'') {
        return Some((f64::from(bytes[2]), 4));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(source: &str) -> Vec<Token> {
        tokenize(source)
            .unwrap()
            .into_iter()
            .map(|(t, _)| t)
            .collect()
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
    fn unknown_characters_are_errors() {
        assert!(tokenize("a # b").is_err());
        assert!(tokenize("$zz").is_err());
    }
}
