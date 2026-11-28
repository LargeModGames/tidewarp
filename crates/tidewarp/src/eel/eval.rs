//! Compiles EEL syntax trees against a variable pool and evaluates them.

use std::collections::HashMap;
use std::ops::Range;

use super::EelError;
use super::lexer::{Token, tokenize};
use super::parser::{BinOp, Expr, parse, parse_tokens};

/// `==` and `!=` treat values closer than this as equal, as EEL2 documents.
const EQUAL_EPSILON: f64 = 0.00001;
/// `loop` and `while` stop after this many rounds.
const MAX_LOOP: u64 = 1 << 20;
/// Each `megabuf` and the shared `gmegabuf` hold at most this many values.
const MEMORY_SLOTS: usize = 1 << 20;
const REGISTERS: usize = 100;

/// Variables shared by every code block that is compiled against this pool.
#[derive(Debug, Default, Clone)]
pub(crate) struct Pool {
    names: HashMap<String, usize>,
    values: Vec<f64>,
    megabuf: Memory,
}

impl Pool {
    /// Returns the slot of a variable, creating it with value 0.
    pub(crate) fn slot(&mut self, name: &str) -> usize {
        let name = name.to_ascii_lowercase();
        if let Some(&slot) = self.names.get(&name) {
            return slot;
        }
        self.values.push(0.0);
        self.names.insert(name, self.values.len() - 1);
        self.values.len() - 1
    }

    pub(crate) fn get(&self, slot: usize) -> f64 {
        self.values[slot]
    }

    pub(crate) fn set(&mut self, slot: usize, value: f64) {
        self.values[slot] = value;
    }
}

/// State shared by all pools: `reg00`-`reg99` and `gmegabuf`.
#[derive(Debug, Clone)]
pub(crate) struct Globals {
    registers: [f64; REGISTERS],
    gmegabuf: Memory,
}

impl Default for Globals {
    fn default() -> Globals {
        Globals {
            registers: [0.0; REGISTERS],
            gmegabuf: Memory::default(),
        }
    }
}

#[derive(Debug, Default, Clone)]
struct Memory {
    data: Vec<f64>,
}

impl Memory {
    fn index(position: f64) -> Option<usize> {
        // EEL2 rounds memory addresses by adding 0.00001 and truncating.
        let index = (position + EQUAL_EPSILON).trunc();
        (index >= 0.0 && index < MEMORY_SLOTS as f64).then_some(index as usize)
    }

    fn get(&self, position: f64) -> f64 {
        Memory::index(position)
            .and_then(|i| self.data.get(i).copied())
            .unwrap_or(0.0)
    }

    fn set(&mut self, position: f64, value: f64) {
        if let Some(i) = Memory::index(position) {
            if i >= self.data.len() {
                self.data.resize(i + 1, 0.0);
            }
            self.data[i] = value;
        }
    }
}

/// A small deterministic random number generator (xorshift64*).
#[derive(Debug, Clone)]
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Rng {
        Rng(seed ^ 0x9e37_79b9_7f4a_7c15 | 1)
    }

    pub(crate) fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// A value in `[0, 1)`.
    pub(crate) fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Everything one evaluation can read and change.
pub(crate) struct Context<'a> {
    pub(crate) pool: &'a mut Pool,
    pub(crate) globals: &'a mut Globals,
    pub(crate) rng: &'a mut Rng,
    /// Evaluation steps left; evaluation stops at 0.
    pub(crate) fuel: &'a mut u64,
}

#[derive(Debug, Clone, Copy)]
enum Func1 {
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Sqr,
    Sqrt,
    Exp,
    Log,
    Log10,
    Abs,
    Sign,
    Int,
    Floor,
    Ceil,
    InvSqrt,
    Bnot,
    Rand,
}

#[derive(Debug, Clone, Copy)]
enum Func2 {
    Pow,
    Atan2,
    Min,
    Max,
    Sigmoid,
    Bor,
    Band,
    Equal,
    Above,
    Below,
}

#[derive(Debug, Clone)]
enum Node {
    Num(f64),
    Local(usize),
    Register(usize),
    Neg(Box<Node>),
    Not(Box<Node>),
    Binary(BinOp, Box<Node>, Box<Node>),
    And(Box<Node>, Box<Node>),
    Or(Box<Node>, Box<Node>),
    Ternary(Box<Node>, Box<Node>, Option<Box<Node>>),
    Assign(Option<BinOp>, Box<Target>, Box<Node>),
    Call1(Func1, Box<Node>),
    Call2(Func2, Box<Node>, Box<Node>),
    Loop(Box<Node>, Box<Node>),
    While(Box<Node>),
    Megabuf(Box<Node>),
    Gmegabuf(Box<Node>),
    Seq(Vec<Node>),
}

#[derive(Debug, Clone)]
enum Target {
    Local(usize),
    Register(usize),
    Megabuf(Node),
    Gmegabuf(Node),
    Ternary(Node, Box<Target>, Box<Target>),
}

/// Compiled equation code, bound to the pool it was compiled against.
#[derive(Debug, Clone)]
pub(crate) struct Program {
    root: Node,
}

impl Program {
    /// Parses and compiles source code, creating its variables in `pool`.
    pub(crate) fn compile(source: &str, pool: &mut Pool) -> Result<Program, EelError> {
        let expr = parse(source)?;
        Ok(Program {
            root: lower(&expr, pool)?,
        })
    }

    /// True when the program has no statements.
    pub(crate) fn is_empty(&self) -> bool {
        matches!(&self.root, Node::Seq(items) if items.is_empty())
    }

    /// Runs the program and returns the value of its last statement.
    pub(crate) fn run(&self, ctx: &mut Context<'_>) -> f64 {
        eval(&self.root, ctx)
    }
}

/// What [`salvage`] keeps of a code block, and each part it leaves out with its error.
pub(crate) struct Salvaged {
    pub(crate) kept: String,
    pub(crate) dropped: Vec<(String, EelError)>,
}

/// Keeps the top-level statements of `source` that compile on their own. A statement that
/// does not compile is tried again one source line at a time. Each token is parsed at most
/// twice, so the work grows linearly with the size of `source`.
pub(crate) fn salvage(source: &str) -> Salvaged {
    let tokens = tokenize(source);
    // A part runs up to the next token, so the comments in it are whole.
    let end = |part: &Range<usize>| tokens.get(part.end).map_or(source.len(), |(_, at)| *at);
    let text = |part: &Range<usize>| &source[tokens[part.start].1..end(part)];
    let check = |part: &Range<usize>| {
        let expr = parse_tokens(tokens[part.clone()].to_vec(), end(part))?;
        lower(&expr, &mut Pool::default()).map(drop)
    };
    let mut kept = Vec::new();
    let mut dropped = Vec::new();
    for statement in statements(&tokens) {
        if check(&statement).is_ok() {
            kept.push(text(&statement));
            continue;
        }
        for line in lines(source, &tokens, statement) {
            match check(&line) {
                Ok(()) => kept.push(text(&line)),
                Err(error) => dropped.push((text(&line).trim().to_string(), error)),
            }
        }
    }
    Salvaged {
        kept: kept.join(";\n"),
        dropped,
    }
}

/// The token ranges between the `;` that are not inside brackets.
fn statements(tokens: &[(Token, usize)]) -> Vec<Range<usize>> {
    let mut parts = Vec::new();
    let (mut start, mut depth) = (0, 0usize);
    for (i, (token, _)) in tokens.iter().enumerate() {
        match token {
            Token::Op("(" | "[") => depth += 1,
            Token::Op(")" | "]") => depth = depth.saturating_sub(1),
            Token::Op(";") if depth == 0 => {
                parts.push(start..i);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(start..tokens.len());
    parts.retain(|part| !part.is_empty());
    parts
}

/// The tokens of `part` split where a line break comes between two of them.
fn lines(source: &str, tokens: &[(Token, usize)], part: Range<usize>) -> Vec<Range<usize>> {
    let mut parts = Vec::new();
    let mut start = part.start;
    for i in part.start + 1..part.end {
        if source[tokens[i - 1].1..tokens[i].1].contains('\n') {
            parts.push(start..i);
            start = i;
        }
    }
    parts.push(start..part.end);
    parts
}

fn register_index(name: &str) -> Option<usize> {
    let digits = name.strip_prefix("reg")?;
    if digits.len() != 2 {
        return None;
    }
    digits.parse().ok()
}

fn lower(expr: &Expr, pool: &mut Pool) -> Result<Node, EelError> {
    let boxed = |e: &Expr, pool: &mut Pool| lower(e, pool).map(Box::new);
    Ok(match expr {
        Expr::Num(v) => Node::Num(*v),
        Expr::Var(name) => match register_index(name) {
            Some(r) => Node::Register(r),
            None => Node::Local(pool.slot(name)),
        },
        Expr::Neg(e) => Node::Neg(boxed(e, pool)?),
        Expr::Not(e) => Node::Not(boxed(e, pool)?),
        Expr::Binary(op, a, b) => Node::Binary(*op, boxed(a, pool)?, boxed(b, pool)?),
        Expr::And(a, b) => Node::And(boxed(a, pool)?, boxed(b, pool)?),
        Expr::Or(a, b) => Node::Or(boxed(a, pool)?, boxed(b, pool)?),
        Expr::Ternary(c, t, e) => Node::Ternary(
            boxed(c, pool)?,
            boxed(t, pool)?,
            e.as_deref().map(|e| boxed(e, pool)).transpose()?,
        ),
        Expr::Assign(op, target, value) => Node::Assign(
            *op,
            Box::new(lower_target(target, pool)?),
            boxed(value, pool)?,
        ),
        Expr::Index(base, index) => match memory_address(base, index.as_deref(), pool)? {
            (true, address) => Node::Gmegabuf(Box::new(address)),
            (false, address) => Node::Megabuf(Box::new(address)),
        },
        Expr::Seq(items) => Node::Seq(
            items
                .iter()
                .map(|e| lower(e, pool))
                .collect::<Result<_, _>>()?,
        ),
        Expr::Call(name, args) => lower_call(name, args, pool)?,
    })
}

/// Lowers `base[index]` and reports whether it addresses the shared `gmem`.
fn memory_address(
    base: &Expr,
    index: Option<&Expr>,
    pool: &mut Pool,
) -> Result<(bool, Node), EelError> {
    let shared = matches!(base, Expr::Var(name) if name == "gmem");
    let base = if shared {
        Node::Num(0.0)
    } else {
        lower(base, pool)?
    };
    let address = match index {
        Some(index) => Node::Binary(BinOp::Add, Box::new(base), Box::new(lower(index, pool)?)),
        None => base,
    };
    Ok((shared, address))
}

fn lower_target(expr: &Expr, pool: &mut Pool) -> Result<Target, EelError> {
    Ok(match expr {
        Expr::Var(name) => match register_index(name) {
            Some(r) => Target::Register(r),
            None => Target::Local(pool.slot(name)),
        },
        Expr::Index(base, index) => match memory_address(base, index.as_deref(), pool)? {
            (true, address) => Target::Gmegabuf(address),
            (false, address) => Target::Megabuf(address),
        },
        Expr::Call(name, args) if name == "megabuf" && args.len() == 1 => {
            Target::Megabuf(lower(&args[0], pool)?)
        }
        Expr::Call(name, args) if name == "gmegabuf" && args.len() == 1 => {
            Target::Gmegabuf(lower(&args[0], pool)?)
        }
        Expr::Ternary(c, t, Some(e)) => Target::Ternary(
            lower(c, pool)?,
            Box::new(lower_target(t, pool)?),
            Box::new(lower_target(e, pool)?),
        ),
        _ => return Err(EelError::new("cannot assign to this expression", 0)),
    })
}

fn lower_call(name: &str, args: &[Expr], pool: &mut Pool) -> Result<Node, EelError> {
    let arity = |n: usize| {
        if args.len() == n {
            Ok(())
        } else {
            Err(EelError::new(
                format!("{name}() takes {n} arguments, got {}", args.len()),
                0,
            ))
        }
    };
    let func1 = match name {
        "sin" => Some(Func1::Sin),
        "cos" => Some(Func1::Cos),
        "tan" => Some(Func1::Tan),
        "asin" => Some(Func1::Asin),
        "acos" => Some(Func1::Acos),
        "atan" => Some(Func1::Atan),
        "sqr" => Some(Func1::Sqr),
        "sqrt" => Some(Func1::Sqrt),
        "exp" => Some(Func1::Exp),
        "log" => Some(Func1::Log),
        "log10" => Some(Func1::Log10),
        "abs" => Some(Func1::Abs),
        "sign" => Some(Func1::Sign),
        "int" => Some(Func1::Int),
        "floor" => Some(Func1::Floor),
        "ceil" => Some(Func1::Ceil),
        "invsqrt" => Some(Func1::InvSqrt),
        "bnot" => Some(Func1::Bnot),
        "rand" => Some(Func1::Rand),
        _ => None,
    };
    if let Some(f) = func1 {
        arity(1)?;
        return Ok(Node::Call1(f, Box::new(lower(&args[0], pool)?)));
    }
    let func2 = match name {
        "pow" => Some(Func2::Pow),
        "atan2" => Some(Func2::Atan2),
        "min" => Some(Func2::Min),
        "max" => Some(Func2::Max),
        "sigmoid" => Some(Func2::Sigmoid),
        "bor" => Some(Func2::Bor),
        "band" => Some(Func2::Band),
        "equal" => Some(Func2::Equal),
        "above" => Some(Func2::Above),
        "below" => Some(Func2::Below),
        _ => None,
    };
    if let Some(f) = func2 {
        arity(2)?;
        return Ok(Node::Call2(
            f,
            Box::new(lower(&args[0], pool)?),
            Box::new(lower(&args[1], pool)?),
        ));
    }
    let compare = match name {
        "_above" => Some(BinOp::Gt),
        "_below" => Some(BinOp::Lt),
        "_aboeq" => Some(BinOp::Ge),
        "_beleq" => Some(BinOp::Le),
        "_equal" => Some(BinOp::Eq),
        "_noteq" => Some(BinOp::Ne),
        _ => None,
    };
    if let Some(op) = compare {
        arity(2)?;
        return Ok(Node::Binary(
            op,
            Box::new(lower(&args[0], pool)?),
            Box::new(lower(&args[1], pool)?),
        ));
    }
    let lowered = |pool: &mut Pool| {
        args.iter()
            .map(|a| lower(a, pool))
            .collect::<Result<Vec<_>, _>>()
    };
    Ok(match name {
        "if" => {
            arity(3)?;
            let mut a = lowered(pool)?.into_iter();
            let (c, t, e) = (a.next(), a.next(), a.next());
            Node::Ternary(
                Box::new(c.unwrap_or(Node::Num(0.0))),
                Box::new(t.unwrap_or(Node::Num(0.0))),
                e.map(Box::new),
            )
        }
        "loop" => {
            arity(2)?;
            let mut a = lowered(pool)?.into_iter();
            Node::Loop(
                Box::new(a.next().unwrap_or(Node::Num(0.0))),
                Box::new(a.next().unwrap_or(Node::Num(0.0))),
            )
        }
        "while" => {
            arity(1)?;
            Node::While(Box::new(lower(&args[0], pool)?))
        }
        "megabuf" => {
            arity(1)?;
            Node::Megabuf(Box::new(lower(&args[0], pool)?))
        }
        "gmegabuf" => {
            arity(1)?;
            Node::Gmegabuf(Box::new(lower(&args[0], pool)?))
        }
        "exec2" => {
            arity(2)?;
            Node::Seq(lowered(pool)?)
        }
        "exec3" => {
            arity(3)?;
            Node::Seq(lowered(pool)?)
        }
        "assign" => {
            arity(2)?;
            Node::Assign(
                None,
                Box::new(lower_target(&args[0], pool)?),
                Box::new(lower(&args[1], pool)?),
            )
        }
        _ => return Err(EelError::new(format!("unknown function {name}()"), 0)),
    })
}

/// Replaces NaN and infinities with 0, so bad math cannot poison the image.
fn finite(value: f64) -> f64 {
    if value.is_finite() { value } else { 0.0 }
}

fn truthy(value: f64) -> bool {
    value != 0.0
}

fn flag(value: bool) -> f64 {
    if value { 1.0 } else { 0.0 }
}

fn to_int(value: f64) -> i64 {
    // `as` saturates, so huge values cannot overflow.
    value as i64
}

fn binary(op: BinOp, a: f64, b: f64) -> f64 {
    match op {
        BinOp::Add => finite(a + b),
        BinOp::Sub => finite(a - b),
        BinOp::Mul => finite(a * b),
        BinOp::Div => {
            if b == 0.0 {
                0.0
            } else {
                finite(a / b)
            }
        }
        BinOp::Mod => {
            let (a, b) = (to_int(a.abs()), to_int(b.abs()));
            if b == 0 { 0.0 } else { (a % b) as f64 }
        }
        BinOp::Pow => finite(a.powf(b)),
        BinOp::Shl => (to_int(a) as i32).wrapping_shl(to_int(b) as u32) as f64,
        BinOp::Shr => (to_int(a) as i32).wrapping_shr(to_int(b) as u32) as f64,
        BinOp::BitOr => (to_int(a) | to_int(b)) as f64,
        BinOp::BitAnd => (to_int(a) & to_int(b)) as f64,
        BinOp::BitXor => (to_int(a) ^ to_int(b)) as f64,
        BinOp::Eq => flag((a - b).abs() < EQUAL_EPSILON),
        BinOp::Ne => flag((a - b).abs() >= EQUAL_EPSILON),
        BinOp::ExactEq => flag(a == b),
        BinOp::ExactNe => flag(a != b),
        BinOp::Lt => flag(a < b),
        BinOp::Gt => flag(a > b),
        BinOp::Le => flag(a <= b),
        BinOp::Ge => flag(a >= b),
    }
}

fn call1(f: Func1, x: f64, rng: &mut Rng) -> f64 {
    finite(match f {
        Func1::Sin => x.sin(),
        Func1::Cos => x.cos(),
        Func1::Tan => x.tan(),
        Func1::Asin => x.asin(),
        Func1::Acos => x.acos(),
        Func1::Atan => x.atan(),
        Func1::Sqr => x * x,
        Func1::Sqrt => x.sqrt(),
        Func1::Exp => x.exp(),
        Func1::Log => x.ln(),
        Func1::Log10 => x.log10(),
        Func1::Abs => x.abs(),
        Func1::Sign => {
            if x > 0.0 {
                1.0
            } else if x < 0.0 {
                -1.0
            } else {
                0.0
            }
        }
        Func1::Int => x.trunc(),
        Func1::Floor => x.floor(),
        Func1::Ceil => x.ceil(),
        Func1::InvSqrt => 1.0 / x.sqrt(),
        Func1::Bnot => flag(x == 0.0),
        Func1::Rand => rng.next_f64() * x.floor().max(1.0),
    })
}

fn call2(f: Func2, a: f64, b: f64) -> f64 {
    finite(match f {
        Func2::Pow => a.powf(b),
        Func2::Atan2 => a.atan2(b),
        Func2::Min => a.min(b),
        Func2::Max => a.max(b),
        Func2::Sigmoid => 1.0 / (1.0 + (-a * b).exp()),
        Func2::Bor => flag(truthy(a) || truthy(b)),
        Func2::Band => flag(truthy(a) && truthy(b)),
        Func2::Equal => flag((a - b).abs() < EQUAL_EPSILON),
        Func2::Above => flag(a > b),
        Func2::Below => flag(a < b),
    })
}

fn eval(node: &Node, ctx: &mut Context<'_>) -> f64 {
    if *ctx.fuel == 0 {
        return 0.0;
    }
    *ctx.fuel -= 1;
    match node {
        Node::Num(v) => *v,
        Node::Local(slot) => ctx.pool.values[*slot],
        Node::Register(r) => ctx.globals.registers[*r],
        Node::Neg(e) => -eval(e, ctx),
        Node::Not(e) => flag(eval(e, ctx) == 0.0),
        Node::Binary(op, a, b) => {
            let a = eval(a, ctx);
            let b = eval(b, ctx);
            binary(*op, a, b)
        }
        Node::And(a, b) => flag(truthy(eval(a, ctx)) && truthy(eval(b, ctx))),
        Node::Or(a, b) => flag(truthy(eval(a, ctx)) || truthy(eval(b, ctx))),
        Node::Ternary(c, t, e) => {
            if truthy(eval(c, ctx)) {
                eval(t, ctx)
            } else {
                e.as_ref().map_or(0.0, |e| eval(e, ctx))
            }
        }
        Node::Assign(op, target, value) => {
            let value = eval(value, ctx);
            // A value cut short by the fuel running out is not written.
            if *ctx.fuel == 0 {
                return 0.0;
            }
            assign(target, *op, value, ctx)
        }
        Node::Call1(f, x) => {
            let x = eval(x, ctx);
            call1(*f, x, ctx.rng)
        }
        Node::Call2(f, a, b) => {
            let a = eval(a, ctx);
            let b = eval(b, ctx);
            call2(*f, a, b)
        }
        Node::Loop(count, body) => {
            let count = eval(count, ctx).floor().clamp(0.0, MAX_LOOP as f64) as u64;
            let mut last = 0.0;
            for _ in 0..count {
                if *ctx.fuel == 0 {
                    break;
                }
                last = eval(body, ctx);
            }
            last
        }
        Node::While(body) => {
            for _ in 0..MAX_LOOP {
                if *ctx.fuel == 0 || !truthy(eval(body, ctx)) {
                    break;
                }
            }
            0.0
        }
        Node::Megabuf(i) => {
            let i = eval(i, ctx);
            ctx.pool.megabuf.get(i)
        }
        Node::Gmegabuf(i) => {
            let i = eval(i, ctx);
            ctx.globals.gmegabuf.get(i)
        }
        Node::Seq(items) => {
            let mut last = 0.0;
            for item in items {
                last = eval(item, ctx);
            }
            last
        }
    }
}

fn assign(target: &Target, op: Option<BinOp>, value: f64, ctx: &mut Context<'_>) -> f64 {
    let combine = |old: f64| op.map_or(value, |op| binary(op, old, value));
    match target {
        Target::Local(slot) => {
            let new = combine(ctx.pool.values[*slot]);
            ctx.pool.values[*slot] = new;
            new
        }
        Target::Register(r) => {
            let new = combine(ctx.globals.registers[*r]);
            ctx.globals.registers[*r] = new;
            new
        }
        Target::Megabuf(i) => {
            let i = eval(i, ctx);
            if *ctx.fuel == 0 {
                return 0.0;
            }
            let new = combine(ctx.pool.megabuf.get(i));
            ctx.pool.megabuf.set(i, new);
            new
        }
        Target::Gmegabuf(i) => {
            let i = eval(i, ctx);
            if *ctx.fuel == 0 {
                return 0.0;
            }
            let new = combine(ctx.globals.gmegabuf.get(i));
            ctx.globals.gmegabuf.set(i, new);
            new
        }
        Target::Ternary(c, t, e) => {
            let condition = truthy(eval(c, ctx));
            if *ctx.fuel == 0 {
                return 0.0;
            }
            if condition {
                assign(t, op, value, ctx)
            } else {
                assign(e, op, value, ctx)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Env {
        pool: Pool,
        globals: Globals,
        rng: Rng,
    }

    impl Env {
        fn new() -> Env {
            Env {
                pool: Pool::default(),
                globals: Globals::default(),
                rng: Rng::new(1),
            }
        }

        fn run_with_fuel(&mut self, source: &str, mut fuel: u64) -> f64 {
            let program = Program::compile(source, &mut self.pool).unwrap();
            let mut ctx = Context {
                pool: &mut self.pool,
                globals: &mut self.globals,
                rng: &mut self.rng,
                fuel: &mut fuel,
            };
            program.run(&mut ctx)
        }

        fn run(&mut self, source: &str) -> f64 {
            self.run_with_fuel(source, u64::MAX)
        }

        fn var(&mut self, name: &str) -> f64 {
            let slot = self.pool.slot(name);
            self.pool.get(slot)
        }
    }

    fn value(source: &str) -> f64 {
        Env::new().run(source)
    }

    #[test]
    fn arithmetic_follows_precedence() {
        assert_eq!(value("1+2*3"), 7.0);
        assert_eq!(value("(1+2)*3"), 9.0);
        assert_eq!(value("2^3^2"), 512.0);
        assert_eq!(value("-2^2"), 4.0);
        assert_eq!(value("7%4*2"), 6.0);
    }

    #[test]
    fn assignment_operators_update_variables() {
        let mut env = Env::new();
        env.run("a = 5; a += 2; a *= 3; a -= 1; a /= 4");
        assert_eq!(env.var("a"), 5.0);
        env.run("b = 7; b %= 4; c = 2; c ^= 3");
        assert_eq!(env.var("b"), 3.0);
        assert_eq!(env.var("c"), 8.0);
    }

    #[test]
    fn an_assignment_to_a_constant_gives_the_value_on_the_right() {
        // Measured in MilkDrop 2: this gives 0.37.
        assert_eq!(value("if(1, 0 = 0.37, 0.9)"), 0.37);
    }

    #[test]
    fn variables_are_case_insensitive_and_persist() {
        let mut env = Env::new();
        env.run("Billy = 5.3;");
        assert_eq!(env.run("billy + 1"), 6.3);
    }

    #[test]
    fn division_by_zero_and_bad_math_give_zero() {
        assert_eq!(value("1/0"), 0.0);
        assert_eq!(value("5%0"), 0.0);
        assert_eq!(value("log(0)"), 0.0);
        assert_eq!(value("sqrt(-1)"), 0.0);
        assert_eq!(value("asin(2)"), 0.0);
        assert_eq!(value("pow(-8, 0.5)"), 0.0);
        assert_eq!(value("invsqrt(0)"), 0.0);
    }

    #[test]
    fn overflowing_arithmetic_gives_zero() {
        assert_eq!(value("1e300 * 1e300"), 0.0);
        assert_eq!(value("x = 1e308; x + x"), 0.0);
        assert_eq!(value("x = 1e308; -x - x"), 0.0);
        assert_eq!(value("x = 1e200; x *= x"), 0.0);
    }

    #[test]
    fn modulo_uses_absolute_integers() {
        assert_eq!(value("-7 % 3"), 1.0);
        assert_eq!(value("7.9 % 3.2"), 1.0);
    }

    #[test]
    fn comparisons_use_an_epsilon() {
        assert_eq!(value("1 == 1.000001"), 1.0);
        assert_eq!(value("1 === 1.000001"), 0.0);
        assert_eq!(value("1 != 1.000001"), 0.0);
        assert_eq!(value("equal(0.3, 0.1+0.2)"), 1.0);
        assert_eq!(value("above(2,1) + below(2,1)*10"), 1.0);
    }

    #[test]
    fn classic_functions() {
        assert_eq!(value("int(-2.7)"), -2.0);
        assert_eq!(value("floor(-2.7)"), -3.0);
        assert_eq!(value("ceil(2.1)"), 3.0);
        assert_eq!(value("sign(-4) + sign(0)*10 + sign(3)*100"), 99.0);
        assert_eq!(value("sqr(3)"), 9.0);
        assert_eq!(value("min(2,5) + max(2,5)"), 7.0);
        assert_eq!(value("bor(0,2) + band(1,0)*10 + bnot(0)*100"), 101.0);
        assert_eq!(value("atan2(1,1)"), std::f64::consts::FRAC_PI_4);
        assert_eq!(value("sigmoid(0, 3)"), 0.5);
        assert_eq!(value("3 | 4"), 7.0);
        assert_eq!(value("6 & 3"), 2.0);
        assert_eq!(value("6 ~ 3"), 5.0);
        assert_eq!(value("1 << 4"), 16.0);
    }

    #[test]
    fn if_evaluates_only_the_chosen_branch() {
        let mut env = Env::new();
        env.run("x = if(1, 5, y = 9)");
        assert_eq!(env.var("x"), 5.0);
        assert_eq!(env.var("y"), 0.0);
        env.run("0 ? z = 1 : w = 2");
        assert_eq!(env.var("z"), 0.0);
        assert_eq!(env.var("w"), 2.0);
        assert_eq!(env.run("0 ? 5"), 0.0);
    }

    #[test]
    fn logical_operators_short_circuit() {
        let mut env = Env::new();
        assert_eq!(env.run("0 && (a = 1)"), 0.0);
        assert_eq!(env.run("2 || (b = 1)"), 1.0);
        assert_eq!(env.var("a") + env.var("b"), 0.0);
        assert_eq!(env.run("!0 + !3"), 1.0);
    }

    #[test]
    fn rand_returns_a_real_number_below_its_whole_argument_or_one() {
        let mut env = Env::new();
        let draws: Vec<f64> = (0..200).map(|_| env.run("rand(4)")).collect();
        assert!(draws.iter().all(|r| (0.0..4.0).contains(r)));
        assert!(draws.iter().any(|r| r.fract() != 0.0));
        let small: Vec<f64> = (0..200).map(|_| env.run("rand(0.5)")).collect();
        assert!(small.iter().all(|r| (0.0..1.0).contains(r)));
        assert!(small.iter().any(|r| *r > 0.5));
        let floored: Vec<f64> = (0..200).map(|_| env.run("rand(1.9)")).collect();
        assert!(floored.iter().all(|r| (0.0..1.0).contains(r)));
        let coin = (0..200).filter(|_| env.run("above(rand(1), .5)") == 1.0);
        assert!(coin.count() > 50);
    }

    #[test]
    fn megabuf_and_brackets_share_local_memory() {
        let mut env = Env::new();
        // x[7] with x = 3 addresses slot 10, the same slot as megabuf(10).
        env.run("megabuf(10) = 4; x = 3; x[7] += 2");
        assert_eq!(env.run("megabuf(10) + x[7]"), 12.0);
        assert_eq!(env.run("megabuf(-1) + megabuf(5000000)"), 0.0);
        env.run("megabuf(-1) = 3; megabuf(5000000) = 3");
    }

    #[test]
    fn gmegabuf_and_registers_are_shared_between_pools() {
        let mut globals = Globals::default();
        let mut rng = Rng::new(1);
        let mut fuel = u64::MAX;
        let mut first = Pool::default();
        let mut second = Pool::default();
        let write = Program::compile(
            "gmegabuf(3) = 7; reg05 = 2; gmem[4] = 1; local = 9",
            &mut first,
        )
        .unwrap();
        let read = Program::compile("gmegabuf(3) + reg05 + gmem[4] + local", &mut second).unwrap();
        write.run(&mut Context {
            pool: &mut first,
            globals: &mut globals,
            rng: &mut rng,
            fuel: &mut fuel,
        });
        let total = read.run(&mut Context {
            pool: &mut second,
            globals: &mut globals,
            rng: &mut rng,
            fuel: &mut fuel,
        });
        assert_eq!(total, 10.0);
    }

    #[test]
    fn loops_run_and_stop() {
        let mut env = Env::new();
        env.run("n = 0; loop(5, n += 1)");
        assert_eq!(env.var("n"), 5.0);
        env.run("m = 0; while(m += 1; m < 10)");
        assert_eq!(env.var("m"), 10.0);
        env.run("k = 0; loop(1e12, k += 1)");
        assert_eq!(env.var("k"), MAX_LOOP as f64);
        env.run("w = 0; while(w += 1; 1)");
        assert_eq!(env.var("w"), MAX_LOOP as f64);
    }

    #[test]
    fn running_out_of_fuel_stops_evaluation() {
        let mut env = Env::new();
        env.run_with_fuel("j = 0; loop(1000000, j += 1)", 1000);
        assert!(env.var("j") < 1000.0);
    }

    #[test]
    fn a_value_cut_short_by_the_fuel_is_not_written() {
        let mut env = Env::new();
        env.run("x = 5");
        // The fuel runs out inside the sum, before the assignment completes.
        env.run_with_fuel("x = 1 + 2 + 3 + 4 + 5 + 6", 4);
        assert_eq!(env.var("x"), 5.0);
    }

    #[test]
    fn exec_and_assign_helpers() {
        let mut env = Env::new();
        assert_eq!(env.run("exec3(a = 1, b = 2, a + b)"), 3.0);
        env.run("assign(c, 4)");
        assert_eq!(env.var("c"), 4.0);
    }

    #[test]
    fn ternary_can_be_an_assignment_target() {
        let mut env = Env::new();
        env.run("a = 1; (a ? b : c) = 8");
        assert_eq!(env.var("b"), 8.0);
        assert_eq!(env.var("c"), 0.0);
    }

    #[test]
    fn unknown_functions_and_wrong_arity_are_errors() {
        let mut pool = Pool::default();
        assert!(Program::compile("frobnicate(1)", &mut pool).is_err());
        assert!(Program::compile("sin(1, 2)", &mut pool).is_err());
        assert!(Program::compile("if(1, 2)", &mut pool).is_err());
    }

    #[test]
    fn empty_program_is_empty() {
        let mut pool = Pool::default();
        assert!(
            Program::compile(" // nothing\n", &mut pool)
                .unwrap()
                .is_empty()
        );
        assert!(!Program::compile("a = 1", &mut pool).unwrap().is_empty());
    }

    #[test]
    fn underscore_comparison_names_compare() {
        let mut env = Env::new();
        for (source, expected) in [
            ("_aboeq(2, 2) + _aboeq(1, 2)", 1.0),
            ("_beleq(2, 2) + _beleq(3, 2)", 1.0),
            ("_above(3, 2) + _below(3, 2)", 1.0),
            ("_equal(2, 2) + _noteq(2, 2)", 1.0),
        ] {
            assert_eq!(env.run(source), expected, "{source}");
        }
    }

    #[test]
    fn salvage_keeps_the_statements_that_compile() {
        let salvaged = salvage("a = 1;; * (b);; c = if(1, 0 = 2, 3); d = frob(1); e = 5; f =");
        let mut env = Env::new();
        env.run(&salvaged.kept);
        assert_eq!((env.var("a"), env.var("c"), env.var("e")), (1.0, 2.0, 5.0));
        let dropped: Vec<&str> = salvaged.dropped.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(dropped, ["* (b)", "d = frob(1)", "f ="]);
    }

    #[test]
    fn a_statement_that_does_not_compile_is_tried_again_line_by_line() {
        for source in [
            "a = 3\nb = 3\n)",
            "x = (1;\na = 3;\nb = 3",
            "a = 3 // # in a comment\n; x = 1 # 2;\nb = 3",
            "a = 3 // keeps its line break\n)\nb = 3",
        ] {
            let salvaged = salvage(source);
            let mut env = Env::new();
            env.run(&salvaged.kept);
            assert_eq!((env.var("a"), env.var("b")), (3.0, 3.0), "{source}");
            assert_eq!(salvaged.dropped.len(), 1, "{source}");
        }
    }

    #[test]
    fn salvage_of_hostile_input_takes_linear_time() {
        let start = std::time::Instant::now();
        let salvaged = salvage(&"a=(\n".repeat(200_000));
        assert_eq!(
            (salvaged.kept.as_str(), salvaged.dropped.len()),
            ("", 200_000)
        );
        assert!(start.elapsed().as_secs() < 5);
    }
}
