//! Tiny expression interpreter for parameter formulas.
//!
//! Grammar: `+ - * /`, parentheses, unary minus, numbers, variables
//! (`A`–`F` = response bytes, `t` = seconds — used by the simulator),
//! and functions `sin cos abs sqrt floor ceil round exp ln min max pow`.
//! No arbitrary code execution: parsing is a fixed recursive-descent parser.

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Num(f64),
    Var(String),
    Neg(Box<Node>),
    Bin(BinOp, Box<Node>, Box<Node>),
    Call(String, Vec<Node>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Op(char),
    LParen,
    RParen,
    Comma,
}

#[derive(Debug, thiserror::Error)]
pub enum FormulaError {
    #[error("syntax error at position {pos}: {msg}")]
    Syntax { pos: usize, msg: String },
    #[error("unknown variable '{0}' (valid: A-F, t)")]
    UnknownVar(String),
    #[error("unknown function '{0}'")]
    UnknownFunc(String),
    #[error("wrong argument count for '{name}': got {got}, want {want}")]
    Arity {
        name: String,
        got: usize,
        want: usize,
    },
    #[error("division by zero")]
    DivByZero,
    #[error("empty expression")]
    Empty,
}

pub struct Formula {
    src: String,
    root: Node,
}

impl Clone for Formula {
    fn clone(&self) -> Self {
        Self {
            src: self.src.clone(),
            root: self.root.clone(),
        }
    }
}

fn tokenize(src: &str) -> Result<Vec<(Tok, usize)>, FormulaError> {
    let mut out = Vec::new();
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit())
        {
            let start = i;
            let mut seen_dot = false;
            while i < chars.len() && (chars[i].is_ascii_digit() || (chars[i] == '.' && !seen_dot)) {
                if chars[i] == '.' {
                    seen_dot = true;
                }
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            let n: f64 = text.parse().map_err(|_| FormulaError::Syntax {
                pos: start,
                msg: format!("bad number '{text}'"),
            })?;
            out.push((Tok::Num(n), start));
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push((Tok::Ident(chars[start..i].iter().collect()), start));
            continue;
        }
        match c {
            '+' | '-' | '*' | '/' => {
                out.push((Tok::Op(c), i));
                i += 1;
            }
            '(' => {
                out.push((Tok::LParen, i));
                i += 1;
            }
            ')' => {
                out.push((Tok::RParen, i));
                i += 1;
            }
            ',' => {
                out.push((Tok::Comma, i));
                i += 1;
            }
            _ => {
                return Err(FormulaError::Syntax {
                    pos: i,
                    msg: format!("unexpected character '{c}'"),
                })
            }
        }
    }
    Ok(out)
}

struct Parser {
    toks: Vec<(Tok, usize)>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&(Tok, usize)> {
        self.toks.get(self.pos)
    }
    fn bump(&mut self) -> Option<(Tok, usize)> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn expr(&mut self) -> Result<Node, FormulaError> {
        let mut lhs = self.term()?;
        loop {
            if matches!(self.peek(), Some((Tok::Op('+'), _))) {
                self.pos += 1;
                let rhs = self.term()?;
                lhs = Node::Bin(BinOp::Add, Box::new(lhs), Box::new(rhs));
            } else if matches!(self.peek(), Some((Tok::Op('-'), _))) {
                self.pos += 1;
                let rhs = self.term()?;
                lhs = Node::Bin(BinOp::Sub, Box::new(lhs), Box::new(rhs));
            } else {
                break;
            }
        }
        Ok(lhs)
    }

    fn term(&mut self) -> Result<Node, FormulaError> {
        let mut lhs = self.unary()?;
        loop {
            if matches!(self.peek(), Some((Tok::Op('*'), _))) {
                self.pos += 1;
                let rhs = self.unary()?;
                lhs = Node::Bin(BinOp::Mul, Box::new(lhs), Box::new(rhs));
            } else if matches!(self.peek(), Some((Tok::Op('/'), _))) {
                self.pos += 1;
                let rhs = self.unary()?;
                lhs = Node::Bin(BinOp::Div, Box::new(lhs), Box::new(rhs));
            } else {
                break;
            }
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> Result<Node, FormulaError> {
        if matches!(self.peek(), Some((Tok::Op('-'), _))) {
            self.pos += 1;
            let inner = self.unary()?;
            return Ok(Node::Neg(Box::new(inner)));
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Node, FormulaError> {
        let Some((tok, pos)) = self.bump() else {
            return Err(FormulaError::Empty);
        };
        match tok {
            Tok::Num(n) => Ok(Node::Num(n)),
            Tok::Ident(name) => {
                if matches!(self.peek(), Some((Tok::LParen, _))) {
                    self.pos += 1;
                    let mut args = Vec::new();
                    if !matches!(self.peek(), Some((Tok::RParen, _))) {
                        loop {
                            args.push(self.expr()?);
                            match self.bump() {
                                Some((Tok::Comma, _)) => continue,
                                Some((Tok::RParen, _)) => break,
                                _ => {
                                    return Err(FormulaError::Syntax {
                                        pos,
                                        msg: format!("expected ',' or ')' after {name}(...)"),
                                    })
                                }
                            }
                        }
                    } else {
                        self.pos += 1; // "()"
                    }
                    Ok(Node::Call(name, args))
                } else {
                    Ok(Node::Var(name))
                }
            }
            Tok::LParen => {
                let inner = self.expr()?;
                match self.bump() {
                    Some((Tok::RParen, _)) => Ok(inner),
                    _ => Err(FormulaError::Syntax {
                        pos,
                        msg: "missing closing parenthesis".into(),
                    }),
                }
            }
            Tok::Op(c) => Err(FormulaError::Syntax {
                pos,
                msg: format!("unexpected operator '{c}'"),
            }),
            Tok::RParen => Err(FormulaError::Syntax {
                pos,
                msg: "unexpected ')'".into(),
            }),
            Tok::Comma => Err(FormulaError::Syntax {
                pos,
                msg: "unexpected ','".into(),
            }),
        }
    }
}

impl fmt::Debug for Formula {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Formula({:?})", self.src)
    }
}

impl Formula {
    pub fn parse(src: &str) -> Result<Self, FormulaError> {
        let toks = tokenize(src)?;
        if toks.is_empty() {
            return Err(FormulaError::Empty);
        }
        let mut p = Parser { toks, pos: 0 };
        let root = p.expr()?;
        if p.pos != p.toks.len() {
            let pos = p.toks[p.pos].1;
            return Err(FormulaError::Syntax {
                pos,
                msg: "trailing tokens".into(),
            });
        }
        Ok(Self {
            src: src.to_string(),
            root,
        })
    }

    pub fn source(&self) -> &str {
        &self.src
    }

    /// Evaluate. `vars` resolves variable names; return `None` for unknown.
    pub fn eval(&self, vars: &dyn Fn(&str) -> Option<f64>) -> Result<f64, FormulaError> {
        eval_node(&self.root, vars)
    }
}

fn eval_node(node: &Node, vars: &dyn Fn(&str) -> Option<f64>) -> Result<f64, FormulaError> {
    match node {
        Node::Num(n) => Ok(*n),
        Node::Var(name) => vars(name).ok_or_else(|| FormulaError::UnknownVar(name.clone())),
        Node::Neg(inner) => Ok(-eval_node(inner, vars)?),
        Node::Bin(op, l, r) => {
            let lv = eval_node(l, vars)?;
            let rv = eval_node(r, vars)?;
            match op {
                BinOp::Add => Ok(lv + rv),
                BinOp::Sub => Ok(lv - rv),
                BinOp::Mul => Ok(lv * rv),
                BinOp::Div => {
                    if rv == 0.0 {
                        Err(FormulaError::DivByZero)
                    } else {
                        Ok(lv / rv)
                    }
                }
            }
        }
        Node::Call(name, args) => {
            let vals: Result<Vec<f64>, FormulaError> =
                args.iter().map(|a| eval_node(a, vars)).collect();
            let vals = vals?;
            match (name.as_str(), vals.len()) {
                ("sin", 1) => Ok(vals[0].sin()),
                ("cos", 1) => Ok(vals[0].cos()),
                ("abs", 1) => Ok(vals[0].abs()),
                ("sqrt", 1) => Ok(vals[0].sqrt()),
                ("floor", 1) => Ok(vals[0].floor()),
                ("ceil", 1) => Ok(vals[0].ceil()),
                ("round", 1) => Ok(vals[0].round()),
                ("exp", 1) => Ok(vals[0].exp()),
                ("ln", 1) => Ok(vals[0].ln()),
                ("min", 2) => Ok(vals[0].min(vals[1])),
                ("max", 2) => Ok(vals[0].max(vals[1])),
                ("pow", 2) => Ok(vals[0].powf(vals[1])),
                (name, n) => {
                    let want = match name {
                        "sin" | "cos" | "abs" | "sqrt" | "floor" | "ceil" | "round" | "exp"
                        | "ln" => 1,
                        "min" | "max" | "pow" => 2,
                        _ => {
                            return Err(FormulaError::UnknownFunc(name.to_string()));
                        }
                    };
                    Err(FormulaError::Arity {
                        name: name.to_string(),
                        got: n,
                        want,
                    })
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ab_vars(a: u8, b: u8) -> impl Fn(&str) -> Option<f64> {
        move |name: &str| match name {
            "A" => Some(a as f64),
            "B" => Some(b as f64),
            _ => None,
        }
    }

    #[test]
    fn precedence() {
        let f = Formula::parse("2 + 3 * 4").unwrap();
        assert_eq!(f.eval(&|_| None).unwrap(), 14.0);
    }

    #[test]
    fn parentheses_and_unary_minus() {
        let f = Formula::parse("(A - 128) * 100 / 128").unwrap();
        assert_eq!(f.eval(&ab_vars(128, 0)).unwrap(), 0.0);
        let f = Formula::parse("-A + 100").unwrap();
        assert_eq!(f.eval(&ab_vars(40, 0)).unwrap(), 60.0);
    }

    #[test]
    fn rpm_formula() {
        let f = Formula::parse("(A*256 + B) / 4").unwrap();
        // 1B FA -> 0x1BFA = 7162 -> 1790.5 rpm
        assert_eq!(f.eval(&ab_vars(0x1B, 0xFA)).unwrap(), 1790.5);
    }

    #[test]
    fn functions() {
        let f = Formula::parse("abs(sin(0)) + floor(2.7)").unwrap();
        assert_eq!(f.eval(&|_| None).unwrap(), 2.0);
        let f = Formula::parse("max(A, B)").unwrap();
        assert_eq!(f.eval(&ab_vars(3, 9)).unwrap(), 9.0);
    }

    #[test]
    fn errors() {
        assert!(Formula::parse("A +").is_err());
        assert!(Formula::parse("").is_err());
        // Unknown variables and functions are caught at evaluation time.
        let f = Formula::parse("A * X").unwrap();
        assert!(matches!(
            f.eval(&|_| None),
            Err(FormulaError::UnknownVar(_))
        ));
        let f = Formula::parse("A * foo(1)").unwrap();
        assert!(matches!(
            f.eval(&|name| if name == "A" { Some(1.0) } else { None }),
            Err(FormulaError::UnknownFunc(_))
        ));
        let f = Formula::parse("1 / 0").unwrap();
        assert!(matches!(f.eval(&|_| None), Err(FormulaError::DivByZero)));
    }
}
