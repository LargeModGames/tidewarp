//! Parser that turns EEL tokens into a syntax tree.

use super::EelError;
use super::lexer::{Token, tokenize};

/// Nesting deeper than this is rejected, so hostile input cannot overflow the stack.
const MAX_DEPTH: usize = 256;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Expr {
    Num(f64),
    Var(String),
    Neg(Box<Expr>),
    Not(Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    /// `cond ? then : else`; a missing else branch gives 0.
    Ternary(Box<Expr>, Box<Expr>, Option<Box<Expr>>),
    /// `target op= value`; `None` is a plain `=`.
    Assign(Option<BinOp>, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
    /// `base[index]`; a missing index reads `base` itself.
    Index(Box<Expr>, Option<Box<Expr>>),
    /// Statements separated by `;`; the value is the last one, or 0 when empty.
    Seq(Vec<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Shl,
    Shr,
    BitOr,
    BitAnd,
    BitXor,
    Eq,
    ExactEq,
    Ne,
    ExactNe,
    Lt,
    Gt,
    Le,
    Ge,
}

pub(crate) fn parse(source: &str) -> Result<Expr, EelError> {
    parse_tokens(tokenize(source), source.len())
}

/// Parses the tokens of code that ends at byte `end` of its source text.
pub(super) fn parse_tokens(tokens: Vec<(Token, usize)>, end: usize) -> Result<Expr, EelError> {
    if let Some((Token::Bad(message), at)) = tokens.iter().find(|(t, _)| matches!(t, Token::Bad(_)))
    {
        return Err(EelError::new(*message, *at));
    }
    let mut parser = Parser {
        tokens,
        pos: 0,
        depth: 0,
        end,
    };
    let expr = parser.sequence()?;
    match parser.tokens.get(parser.pos) {
        None => Ok(expr),
        Some((_, at)) => Err(EelError::new("unexpected token", *at)),
    }
}

struct Parser {
    tokens: Vec<(Token, usize)>,
    pos: usize,
    depth: usize,
    end: usize,
}

impl Parser {
    fn peek_op(&self) -> Option<&'static str> {
        match self.tokens.get(self.pos) {
            Some((Token::Op(op), _)) => Some(op),
            _ => None,
        }
    }

    fn eat(&mut self, op: &str) -> bool {
        if self.peek_op() == Some(op) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn offset(&self) -> usize {
        self.tokens.get(self.pos).map_or(self.end, |(_, at)| *at)
    }

    fn expect(&mut self, op: &str) -> Result<(), EelError> {
        if self.eat(op) {
            Ok(())
        } else {
            Err(EelError::new(format!("expected '{op}'"), self.offset()))
        }
    }

    fn enter(&mut self) -> Result<(), EelError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            Err(EelError::new("code is nested too deeply", self.offset()))
        } else {
            Ok(())
        }
    }

    /// Statements separated by `;`, up to `)`, `,`, `:` or the end.
    fn sequence(&mut self) -> Result<Expr, EelError> {
        let mut items = Vec::new();
        loop {
            match self.peek_op() {
                Some(";") => {
                    self.pos += 1;
                    continue;
                }
                Some(")" | "," | ":" | "]") => break,
                _ if self.pos >= self.tokens.len() => break,
                _ => {}
            }
            items.push(self.assignment()?);
            if !self.eat(";") {
                break;
            }
        }
        Ok(if items.len() == 1 {
            items.remove(0)
        } else {
            Expr::Seq(items)
        })
    }

    fn assignment(&mut self) -> Result<Expr, EelError> {
        self.enter()?;
        let target = self.ternary()?;
        let op = match self.peek_op() {
            Some("=") => Some(None),
            Some("+=") => Some(Some(BinOp::Add)),
            Some("-=") => Some(Some(BinOp::Sub)),
            Some("*=") => Some(Some(BinOp::Mul)),
            Some("/=") => Some(Some(BinOp::Div)),
            Some("%=") => Some(Some(BinOp::Mod)),
            Some("^=") => Some(Some(BinOp::Pow)),
            Some("|=") => Some(Some(BinOp::BitOr)),
            Some("&=") => Some(Some(BinOp::BitAnd)),
            Some("~=") => Some(Some(BinOp::BitXor)),
            _ => None,
        };
        let result = match op {
            Some(op) => {
                let at = self.offset();
                self.pos += 1;
                // MilkDrop compiles `0 = x` and gives the value of `x`.
                let constant = op.is_none() && matches!(target, Expr::Num(_));
                if !constant && !is_assignable(&target) {
                    return Err(EelError::new("cannot assign to this expression", at));
                }
                let value = self.assignment()?;
                if constant {
                    value
                } else {
                    Expr::Assign(op, Box::new(target), Box::new(value))
                }
            }
            None => target,
        };
        self.depth -= 1;
        Ok(result)
    }

    fn ternary(&mut self) -> Result<Expr, EelError> {
        let cond = self.logic()?;
        if !self.eat("?") {
            return Ok(cond);
        }
        let then = self.branch()?;
        let otherwise = if self.eat(":") {
            Some(Box::new(self.branch()?))
        } else {
            None
        };
        Ok(Expr::Ternary(Box::new(cond), Box::new(then), otherwise))
    }

    /// A ternary branch: one assignment, or a parenthesized sequence.
    fn branch(&mut self) -> Result<Expr, EelError> {
        self.assignment()
    }

    // Each link of an operator chain makes the tree one level deeper, so every link
    // counts against the depth limit until the whole chain is parsed.

    fn logic(&mut self) -> Result<Expr, EelError> {
        let mut left = self.comparison()?;
        let mut links = 0;
        loop {
            let and = if self.eat("&&") {
                true
            } else if self.eat("||") {
                false
            } else {
                self.depth -= links;
                return Ok(left);
            };
            self.enter()?;
            links += 1;
            let right = Box::new(self.comparison()?);
            left = if and {
                Expr::And(Box::new(left), right)
            } else {
                Expr::Or(Box::new(left), right)
            };
        }
    }

    fn binary_level(
        &mut self,
        ops: &[(&str, BinOp)],
        next: fn(&mut Self) -> Result<Expr, EelError>,
    ) -> Result<Expr, EelError> {
        let mut left = next(self)?;
        let mut links = 0;
        'outer: loop {
            for (text, op) in ops {
                if self.eat(text) {
                    self.enter()?;
                    links += 1;
                    left = Expr::Binary(*op, Box::new(left), Box::new(next(self)?));
                    continue 'outer;
                }
            }
            self.depth -= links;
            return Ok(left);
        }
    }

    fn comparison(&mut self) -> Result<Expr, EelError> {
        self.binary_level(
            &[
                ("===", BinOp::ExactEq),
                ("!==", BinOp::ExactNe),
                ("==", BinOp::Eq),
                ("!=", BinOp::Ne),
                ("<=", BinOp::Le),
                (">=", BinOp::Ge),
                ("<", BinOp::Lt),
                (">", BinOp::Gt),
            ],
            Self::bitwise,
        )
    }

    fn bitwise(&mut self) -> Result<Expr, EelError> {
        self.binary_level(
            &[
                ("|", BinOp::BitOr),
                ("&", BinOp::BitAnd),
                ("~", BinOp::BitXor),
            ],
            Self::additive,
        )
    }

    fn additive(&mut self) -> Result<Expr, EelError> {
        self.binary_level(
            &[("+", BinOp::Add), ("-", BinOp::Sub)],
            Self::multiplicative,
        )
    }

    fn multiplicative(&mut self) -> Result<Expr, EelError> {
        self.binary_level(&[("*", BinOp::Mul), ("/", BinOp::Div)], Self::modulo)
    }

    fn modulo(&mut self) -> Result<Expr, EelError> {
        self.binary_level(
            &[("%", BinOp::Mod), ("<<", BinOp::Shl), (">>", BinOp::Shr)],
            Self::power,
        )
    }

    fn power(&mut self) -> Result<Expr, EelError> {
        let base = self.unary()?;
        if self.eat("^") {
            self.enter()?;
            let exponent = self.power()?;
            self.depth -= 1;
            return Ok(Expr::Binary(BinOp::Pow, Box::new(base), Box::new(exponent)));
        }
        Ok(base)
    }

    fn unary(&mut self) -> Result<Expr, EelError> {
        self.enter()?;
        let result = if self.eat("-") {
            Expr::Neg(Box::new(self.unary()?))
        } else if self.eat("!") {
            Expr::Not(Box::new(self.unary()?))
        } else if self.eat("+") {
            self.unary()?
        } else {
            self.postfix()?
        };
        self.depth -= 1;
        Ok(result)
    }

    fn postfix(&mut self) -> Result<Expr, EelError> {
        let mut expr = self.primary()?;
        let mut links = 0;
        while self.eat("[") {
            self.enter()?;
            links += 1;
            let index = if self.peek_op() == Some("]") {
                None
            } else {
                Some(Box::new(self.sequence()?))
            };
            self.expect("]")?;
            expr = Expr::Index(Box::new(expr), index);
        }
        self.depth -= links;
        Ok(expr)
    }

    fn primary(&mut self) -> Result<Expr, EelError> {
        let at = self.offset();
        let Some((token, _)) = self.tokens.get(self.pos).cloned() else {
            return Err(EelError::new("unexpected end of code", at));
        };
        self.pos += 1;
        match token {
            Token::Num(value) => Ok(Expr::Num(value)),
            Token::Ident(name) => {
                if !self.eat("(") {
                    return Ok(Expr::Var(name));
                }
                let mut args = Vec::new();
                if !self.eat(")") {
                    loop {
                        args.push(self.sequence()?);
                        if self.eat(")") {
                            break;
                        }
                        self.expect(",")?;
                    }
                }
                Ok(Expr::Call(name, args))
            }
            Token::Op("(") => {
                self.enter()?;
                let inner = self.sequence()?;
                self.depth -= 1;
                self.expect(")")?;
                Ok(inner)
            }
            Token::Op(_) => Err(EelError::new("unexpected operator", at)),
            Token::Bad(message) => Err(EelError::new(message, at)),
        }
    }
}

/// Assignments may target a variable, a memory slot, `megabuf(i)`, `gmegabuf(i)`,
/// or a ternary whose branches are assignable.
fn is_assignable(expr: &Expr) -> bool {
    match expr {
        Expr::Var(_) | Expr::Index(..) => true,
        Expr::Call(name, args) => {
            matches!(name.as_str(), "megabuf" | "gmegabuf") && args.len() == 1
        }
        Expr::Ternary(_, then, Some(otherwise)) => is_assignable(then) && is_assignable(otherwise),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn num(v: f64) -> Box<Expr> {
        Box::new(Expr::Num(v))
    }

    fn var(name: &str) -> Box<Expr> {
        Box::new(Expr::Var(name.into()))
    }

    #[test]
    fn multiplication_binds_tighter_than_addition() {
        assert_eq!(
            parse("1+2*3").unwrap(),
            Expr::Binary(
                BinOp::Add,
                num(1.0),
                Box::new(Expr::Binary(BinOp::Mul, num(2.0), num(3.0)))
            )
        );
    }

    #[test]
    fn modulo_binds_tighter_than_multiplication() {
        assert_eq!(
            parse("a*b%c").unwrap(),
            Expr::Binary(
                BinOp::Mul,
                var("a"),
                Box::new(Expr::Binary(BinOp::Mod, var("b"), var("c")))
            )
        );
    }

    #[test]
    fn unary_minus_binds_tighter_than_power() {
        assert_eq!(
            parse("-2^2").unwrap(),
            Expr::Binary(BinOp::Pow, Box::new(Expr::Neg(num(2.0))), num(2.0))
        );
    }

    #[test]
    fn power_is_right_associative() {
        assert_eq!(
            parse("a^b^c").unwrap(),
            Expr::Binary(
                BinOp::Pow,
                var("a"),
                Box::new(Expr::Binary(BinOp::Pow, var("b"), var("c")))
            )
        );
    }

    #[test]
    fn assignment_is_right_associative() {
        assert_eq!(
            parse("a=b=1").unwrap(),
            Expr::Assign(
                None,
                var("a"),
                Box::new(Expr::Assign(None, var("b"), num(1.0)))
            )
        );
    }

    #[test]
    fn ternary_branches_can_assign() {
        assert_eq!(
            parse("a<5 ? b=6 : c=7").unwrap(),
            Expr::Ternary(
                Box::new(Expr::Binary(BinOp::Lt, var("a"), num(5.0))),
                Box::new(Expr::Assign(None, var("b"), num(6.0))),
                Some(Box::new(Expr::Assign(None, var("c"), num(7.0)))),
            )
        );
    }

    #[test]
    fn function_arguments_can_hold_sequences() {
        assert_eq!(
            parse("loop(2, a+=1; b=a)").unwrap(),
            Expr::Call(
                "loop".into(),
                vec![
                    Expr::Num(2.0),
                    Expr::Seq(vec![
                        Expr::Assign(Some(BinOp::Add), var("a"), num(1.0)),
                        Expr::Assign(None, var("b"), var("a")),
                    ]),
                ]
            )
        );
    }

    #[test]
    fn statements_and_empty_statements() {
        assert_eq!(
            parse(";;a=1;;b=2;").unwrap(),
            Expr::Seq(vec![
                Expr::Assign(None, var("a"), num(1.0)),
                Expr::Assign(None, var("b"), num(2.0))
            ])
        );
        assert_eq!(parse("").unwrap(), Expr::Seq(vec![]));
    }

    #[test]
    fn megabuf_calls_and_brackets_are_assignable() {
        assert!(matches!(
            parse("megabuf(3)=1").unwrap(),
            Expr::Assign(None, _, _)
        ));
        assert!(matches!(parse("x[2]=1").unwrap(), Expr::Assign(None, _, _)));
        assert!(parse("sin(3)=1").is_err());
    }

    #[test]
    fn a_plain_assignment_to_a_number_is_the_value_on_the_right() {
        assert_eq!(parse("1=2").unwrap(), Expr::Num(2.0));
        assert!(parse("1+=2").is_err());
    }

    #[test]
    fn missing_tokens_are_errors_not_panics() {
        for bad in ["(", "a+", "sin(1,", "a ? ", ")", "a b", "x[1"] {
            assert!(parse(bad).is_err(), "{bad} should fail");
        }
    }

    #[test]
    fn deep_nesting_is_an_error() {
        let deep = "(".repeat(5000) + "1" + &")".repeat(5000);
        assert!(parse(&deep).is_err());
        let minus = "-".repeat(5000) + "1";
        assert!(parse(&minus).is_err());
    }

    #[test]
    fn long_operator_chains_are_errors() {
        for op in ["+", "*", "&&", "==", "|"] {
            let chain = vec!["1"; 100_000].join(op);
            assert!(parse(&chain).is_err(), "{op} chain should fail");
        }
        let index = "x".to_string() + &"[0]".repeat(100_000);
        assert!(parse(&index).is_err());
    }

    #[test]
    fn realistic_chains_and_nesting_still_parse() {
        let sum = vec!["a"; 150].join("+");
        assert!(parse(&sum).is_ok());
        let nested_if = (0..12).fold("1".to_string(), |inner, i| {
            format!("if(equal(c,{i}),{i}*2+b, {inner})")
        });
        assert!(parse(&format!("x = .5*{nested_if}")).is_ok());
    }
}
