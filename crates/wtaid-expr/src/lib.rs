//! Safe expressions for indicator profiles.
//!
//! This is deliberately not a scripting language: there are no assignments,
//! loops, strings, I/O or side effects. An expression is parsed once and then
//! evaluated against a variable lookup on every telemetry frame.
//!
//! Grammar, lowest precedence first:
//!
//! ```text
//! expression := or
//! or         := and ( "||" and )*
//! and        := equality ( "&&" equality )*
//! equality   := comparison ( ("==" | "!=") comparison )*
//! comparison := additive ( ("<" | "<=" | ">" | ">=") additive )*
//! additive   := multiplicative ( ("+" | "-") multiplicative )*
//! multiplicative := unary ( ("*" | "/" | "%") unary )*
//! unary      := ("-" | "!") unary | primary
//! primary    := number | "(" expression ")" | identifier | identifier "(" args ")"
//! ```
//!
//! `min`, `max`, `abs`, `clamp`, `sqrt`, `round`, `floor` and `ceil` are the
//! available functions. `pi` is a constant. Missing variables, division by
//! zero, non-finite results and type mismatches evaluate to "no value", never
//! to a panic.

use std::collections::BTreeSet;
use std::fmt;

/// A parsed expression, ready to be evaluated.
#[derive(Debug, Clone, PartialEq)]
pub struct Expression {
    ast: Node,
}

impl Expression {
    /// Parse an expression.
    ///
    /// # Errors
    ///
    /// Returns a [`ParseError`] with a byte position for invalid syntax.
    pub fn parse(source: &str) -> Result<Self, ParseError> {
        let tokens = Lexer::new(source).tokens()?;
        let mut parser = Parser { tokens, index: 0 };
        let ast = parser.parse_expression()?;
        if parser.peek() != &Token::End {
            return Err(parser.error("unexpected trailing input"));
        }
        Ok(Self { ast })
    }

    /// Evaluate a numeric expression. Boolean results are not accepted.
    #[must_use]
    pub fn eval(&self, lookup: &dyn Fn(&str) -> Option<f64>) -> Option<f64> {
        match eval_node(&self.ast, lookup)? {
            Value::Number(number) => number.is_finite().then_some(number),
            Value::Bool(_) => None,
        }
    }

    /// Evaluate a condition. Numeric results are not accepted.
    #[must_use]
    pub fn eval_condition(&self, lookup: &dyn Fn(&str) -> Option<f64>) -> Option<bool> {
        match eval_node(&self.ast, lookup)? {
            Value::Bool(value) => Some(value),
            Value::Number(_) => None,
        }
    }

    /// Variable names used by the expression, sorted and deduplicated.
    #[must_use]
    pub fn variables(&self) -> Vec<&str> {
        let mut set = BTreeSet::new();
        self.ast.collect_variables(&mut set);
        set.into_iter().collect()
    }
}

fn eval_node(node: &Node, lookup: &dyn Fn(&str) -> Option<f64>) -> Option<Value> {
    match node {
        Node::Number(number) => finite(*number),
        Node::Variable(name) => {
            if name == "pi" {
                finite(std::f64::consts::PI)
            } else {
                finite(lookup(name)?)
            }
        }
        Node::Unary(operator, inner) => match operator {
            UnaryOp::Neg => finite(-number(inner, lookup)?),
            UnaryOp::Not => Some(Value::Bool(!boolean(inner, lookup)?)),
        },
        Node::Binary(operator, left, right) => match operator {
            BinaryOp::And => {
                if boolean(left, lookup)? {
                    Some(Value::Bool(boolean(right, lookup)?))
                } else {
                    Some(Value::Bool(false))
                }
            }
            BinaryOp::Or => {
                if boolean(left, lookup)? {
                    Some(Value::Bool(true))
                } else {
                    Some(Value::Bool(boolean(right, lookup)?))
                }
            }
            _ => {
                let left = number(left, lookup)?;
                let right = number(right, lookup)?;
                match operator {
                    BinaryOp::Add => finite(left + right),
                    BinaryOp::Sub => finite(left - right),
                    BinaryOp::Mul => finite(left * right),
                    BinaryOp::Div if right == 0.0 => None,
                    BinaryOp::Div => finite(left / right),
                    BinaryOp::Rem if right == 0.0 => None,
                    BinaryOp::Rem => finite(left % right),
                    BinaryOp::Eq => Some(Value::Bool(close(left, right))),
                    BinaryOp::Ne => Some(Value::Bool(!close(left, right))),
                    BinaryOp::Lt => Some(Value::Bool(left < right)),
                    BinaryOp::Le => Some(Value::Bool(left <= right)),
                    BinaryOp::Gt => Some(Value::Bool(left > right)),
                    BinaryOp::Ge => Some(Value::Bool(left >= right)),
                    BinaryOp::And | BinaryOp::Or => unreachable!("handled above"),
                }
            }
        },
        Node::Call(function, arguments) => {
            // Functions have at most three arguments (clamp); avoid a heap
            // allocation on every evaluation.
            let mut values = [0.0_f64; 3];
            if arguments.len() > values.len() {
                return None;
            }
            for (slot, argument) in values.iter_mut().zip(arguments) {
                *slot = number(argument, lookup)?;
            }
            evaluate_function(*function, &values[..arguments.len()])
        }
    }
}

fn finite(number: f64) -> Option<Value> {
    number.is_finite().then_some(Value::Number(number))
}

fn number(node: &Node, lookup: &dyn Fn(&str) -> Option<f64>) -> Option<f64> {
    match eval_node(node, lookup)? {
        Value::Number(number) if number.is_finite() => Some(number),
        _ => None,
    }
}

fn boolean(node: &Node, lookup: &dyn Fn(&str) -> Option<f64>) -> Option<bool> {
    match eval_node(node, lookup)? {
        Value::Bool(value) => Some(value),
        Value::Number(_) => None,
    }
}

fn close(left: f64, right: f64) -> bool {
    (left - right).abs() <= 1e-9 * left.abs().max(right.abs()).max(1.0)
}

fn evaluate_function(function: Function, values: &[f64]) -> Option<Value> {
    match function {
        Function::Min => finite(values[0].min(values[1])),
        Function::Max => finite(values[0].max(values[1])),
        Function::Abs => finite(values[0].abs()),
        Function::Sqrt if values[0] < 0.0 => None,
        Function::Sqrt => finite(values[0].sqrt()),
        Function::Round => finite(values[0].round()),
        Function::Floor => finite(values[0].floor()),
        Function::Ceil => finite(values[0].ceil()),
        Function::Clamp => {
            let (value, low, high) = (values[0], values[1], values[2]);
            if low > high {
                None
            } else {
                finite(value.clamp(low, high))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Number(f64),
    Variable(String),
    Unary(UnaryOp, Box<Node>),
    Binary(BinaryOp, Box<Node>, Box<Node>),
    Call(Function, Vec<Node>),
}

impl Node {
    fn collect_variables<'a>(&'a self, set: &mut BTreeSet<&'a str>) {
        match self {
            Self::Variable(name) if name != "pi" => {
                set.insert(name);
            }
            Self::Unary(_, inner) => inner.collect_variables(set),
            Self::Binary(_, left, right) => {
                left.collect_variables(set);
                right.collect_variables(set);
            }
            Self::Call(_, arguments) => {
                for argument in arguments {
                    argument.collect_variables(set);
                }
            }
            Self::Number(_) | Self::Variable(_) => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnaryOp {
    Neg,
    Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Function {
    Min,
    Max,
    Abs,
    Clamp,
    Sqrt,
    Round,
    Floor,
    Ceil,
}

impl Function {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "min" => Self::Min,
            "max" => Self::Max,
            "abs" => Self::Abs,
            "clamp" => Self::Clamp,
            "sqrt" => Self::Sqrt,
            "round" => Self::Round,
            "floor" => Self::Floor,
            "ceil" => Self::Ceil,
            _ => return None,
        })
    }

    fn arity(self) -> usize {
        match self {
            Self::Clamp => 3,
            Self::Min | Self::Max => 2,
            Self::Abs | Self::Sqrt | Self::Round | Self::Floor | Self::Ceil => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Value {
    Number(f64),
    Bool(bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// Byte offset in the source.
    pub position: usize,
    /// Human-readable explanation.
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "at {}: {}", self.position, self.message)
    }
}

impl std::error::Error for ParseError {}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    LeftParen,
    RightParen,
    Comma,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Not,
    End,
}

struct Lexer<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Lexer<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            bytes: source.as_bytes(),
            position: 0,
        }
    }

    fn tokens(mut self) -> Result<Vec<(Token, usize)>, ParseError> {
        let mut tokens = Vec::new();
        loop {
            self.skip_whitespace();
            let start = self.position;
            let Some(byte) = self.peek() else {
                tokens.push((Token::End, start));
                return Ok(tokens);
            };
            let token = match byte {
                b'0'..=b'9' | b'.' => self.number()?,
                b'a'..=b'z' | b'A'..=b'Z' | b'_' => self.identifier(),
                b'+' => self.single(Token::Plus),
                b'-' => self.single(Token::Minus),
                b'*' => self.single(Token::Star),
                b'/' => self.single(Token::Slash),
                b'%' => self.single(Token::Percent),
                b'(' => self.single(Token::LeftParen),
                b')' => self.single(Token::RightParen),
                b',' => self.single(Token::Comma),
                b'=' => {
                    self.position += 1;
                    if self.peek() == Some(b'=') {
                        self.position += 1;
                        Token::Eq
                    } else {
                        return Err(ParseError {
                            position: start,
                            message: "use '==' for comparison".to_string(),
                        });
                    }
                }
                b'!' => {
                    self.position += 1;
                    if self.peek() == Some(b'=') {
                        self.position += 1;
                        Token::Ne
                    } else {
                        Token::Not
                    }
                }
                b'<' => {
                    self.position += 1;
                    if self.peek() == Some(b'=') {
                        self.position += 1;
                        Token::Le
                    } else {
                        Token::Lt
                    }
                }
                b'>' => {
                    self.position += 1;
                    if self.peek() == Some(b'=') {
                        self.position += 1;
                        Token::Ge
                    } else {
                        Token::Gt
                    }
                }
                b'&' => {
                    self.position += 1;
                    if self.peek() == Some(b'&') {
                        self.position += 1;
                        Token::And
                    } else {
                        return Err(ParseError {
                            position: start,
                            message: "use '&&' for logical and".to_string(),
                        });
                    }
                }
                b'|' => {
                    self.position += 1;
                    if self.peek() == Some(b'|') {
                        self.position += 1;
                        Token::Or
                    } else {
                        return Err(ParseError {
                            position: start,
                            message: "use '||' for logical or".to_string(),
                        });
                    }
                }
                _ => {
                    return Err(ParseError {
                        position: start,
                        message: format!("unexpected character {:?}", byte as char),
                    });
                }
            };
            tokens.push((token, start));
        }
    }

    fn skip_whitespace(&mut self) {
        while self.peek().is_some_and(|byte| byte.is_ascii_whitespace()) {
            self.position += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.position).copied()
    }

    fn single(&mut self, token: Token) -> Token {
        self.position += 1;
        token
    }

    fn identifier(&mut self) -> Token {
        let start = self.position;
        while self
            .peek()
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            self.position += 1;
        }
        Token::Ident(String::from_utf8_lossy(&self.bytes[start..self.position]).to_string())
    }

    fn number(&mut self) -> Result<Token, ParseError> {
        let start = self.position;
        while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            self.position += 1;
        }
        if self.peek() == Some(b'.') {
            self.position += 1;
            while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
                self.position += 1;
            }
        }
        if self.peek().is_some_and(|byte| byte == b'e' || byte == b'E') {
            self.position += 1;
            if self.peek().is_some_and(|byte| byte == b'+' || byte == b'-') {
                self.position += 1;
            }
            let digits = self.position;
            while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
                self.position += 1;
            }
            if digits == self.position {
                return Err(ParseError {
                    position: start,
                    message: "exponent has no digits".to_string(),
                });
            }
        }
        let text = std::str::from_utf8(&self.bytes[start..self.position]).unwrap_or("");
        text.parse::<f64>()
            .map(Token::Number)
            .map_err(|_| ParseError {
                position: start,
                message: format!("invalid number {text:?}"),
            })
    }
}

struct Parser {
    tokens: Vec<(Token, usize)>,
    index: usize,
}

impl Parser {
    fn peek(&self) -> &Token {
        &self.tokens[self.index.min(self.tokens.len() - 1)].0
    }

    fn peek_position(&self) -> usize {
        self.tokens[self.index.min(self.tokens.len() - 1)].1
    }

    fn advance(&mut self) -> Token {
        let token = self.peek().clone();
        if self.index < self.tokens.len() - 1 {
            self.index += 1;
        }
        token
    }

    fn error(&self, message: impl Into<String>) -> ParseError {
        ParseError {
            position: self.peek_position(),
            message: message.into(),
        }
    }

    fn expect(&mut self, expected: &Token, what: &str) -> Result<(), ParseError> {
        if self.peek() == expected {
            self.advance();
            Ok(())
        } else {
            Err(self.error(format!("expected {what}")))
        }
    }

    fn parse_expression(&mut self) -> Result<Node, ParseError> {
        self.parse_or()
    }

    fn parse_or(&mut self) -> Result<Node, ParseError> {
        let mut node = self.parse_and()?;
        while self.peek() == &Token::Or {
            self.advance();
            let right = self.parse_and()?;
            node = Node::Binary(BinaryOp::Or, Box::new(node), Box::new(right));
        }
        Ok(node)
    }

    fn parse_and(&mut self) -> Result<Node, ParseError> {
        let mut node = self.parse_equality()?;
        while self.peek() == &Token::And {
            self.advance();
            let right = self.parse_equality()?;
            node = Node::Binary(BinaryOp::And, Box::new(node), Box::new(right));
        }
        Ok(node)
    }

    fn parse_equality(&mut self) -> Result<Node, ParseError> {
        let mut node = self.parse_comparison()?;
        loop {
            let operator = match self.peek() {
                Token::Eq => BinaryOp::Eq,
                Token::Ne => BinaryOp::Ne,
                _ => break,
            };
            self.advance();
            let right = self.parse_comparison()?;
            node = Node::Binary(operator, Box::new(node), Box::new(right));
        }
        Ok(node)
    }

    fn parse_comparison(&mut self) -> Result<Node, ParseError> {
        let mut node = self.parse_additive()?;
        loop {
            let operator = match self.peek() {
                Token::Lt => BinaryOp::Lt,
                Token::Le => BinaryOp::Le,
                Token::Gt => BinaryOp::Gt,
                Token::Ge => BinaryOp::Ge,
                _ => break,
            };
            self.advance();
            let right = self.parse_additive()?;
            node = Node::Binary(operator, Box::new(node), Box::new(right));
        }
        Ok(node)
    }

    fn parse_additive(&mut self) -> Result<Node, ParseError> {
        let mut node = self.parse_multiplicative()?;
        loop {
            let operator = match self.peek() {
                Token::Plus => BinaryOp::Add,
                Token::Minus => BinaryOp::Sub,
                _ => break,
            };
            self.advance();
            let right = self.parse_multiplicative()?;
            node = Node::Binary(operator, Box::new(node), Box::new(right));
        }
        Ok(node)
    }

    fn parse_multiplicative(&mut self) -> Result<Node, ParseError> {
        let mut node = self.parse_unary()?;
        loop {
            let operator = match self.peek() {
                Token::Star => BinaryOp::Mul,
                Token::Slash => BinaryOp::Div,
                Token::Percent => BinaryOp::Rem,
                _ => break,
            };
            self.advance();
            let right = self.parse_unary()?;
            node = Node::Binary(operator, Box::new(node), Box::new(right));
        }
        Ok(node)
    }

    fn parse_unary(&mut self) -> Result<Node, ParseError> {
        match self.peek() {
            Token::Minus => {
                self.advance();
                Ok(Node::Unary(UnaryOp::Neg, Box::new(self.parse_unary()?)))
            }
            Token::Not => {
                self.advance();
                Ok(Node::Unary(UnaryOp::Not, Box::new(self.parse_unary()?)))
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Result<Node, ParseError> {
        match self.advance() {
            Token::Number(number) => Ok(Node::Number(number)),
            Token::Ident(name) => {
                if self.peek() == &Token::LeftParen {
                    self.advance();
                    let function = Function::from_name(&name)
                        .ok_or_else(|| self.error(format!("unknown function {name:?}")))?;
                    let mut arguments = Vec::new();
                    if self.peek() != &Token::RightParen {
                        loop {
                            arguments.push(self.parse_expression()?);
                            if self.peek() == &Token::Comma {
                                self.advance();
                            } else {
                                break;
                            }
                        }
                    }
                    self.expect(&Token::RightParen, "')'")?;
                    if arguments.len() != function.arity() {
                        return Err(self.error(format!(
                            "{} expects {} argument(s), got {}",
                            name,
                            function.arity(),
                            arguments.len()
                        )));
                    }
                    Ok(Node::Call(function, arguments))
                } else {
                    Ok(Node::Variable(name))
                }
            }
            Token::LeftParen => {
                let node = self.parse_expression()?;
                self.expect(&Token::RightParen, "')'")?;
                Ok(node)
            }
            Token::End => Err(self.error("unexpected end of expression")),
            other => Err(self.error(format!("expected a value, got {other:?}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(source: &str) -> Option<f64> {
        Expression::parse(source)
            .expect("parse")
            .eval(&|name| match name {
                "ias" => Some(300.0),
                "ny" => Some(4.0),
                _ => None,
            })
    }

    fn condition(source: &str) -> Option<bool> {
        Expression::parse(source)
            .expect("parse")
            .eval_condition(&|name| match name {
                "ias" => Some(300.0),
                "ny" => Some(4.0),
                _ => None,
            })
    }

    #[test]
    fn arithmetic_and_precedence() {
        assert_eq!(eval("1 + 2 * 3"), Some(7.0));
        assert_eq!(eval("(1 + 2) * 3"), Some(9.0));
        assert_eq!(eval("-2 * 3 + 1"), Some(-5.0));
        assert_eq!(eval("7 % 4"), Some(3.0));
        assert_eq!(eval("2 * (3 + 4) - 1"), Some(13.0));
    }

    #[test]
    fn variables_and_constants() {
        assert_eq!(eval("ias * 3.6"), Some(1080.0));
        assert_eq!(eval("pi"), Some(std::f64::consts::PI));
        assert_eq!(eval("unknown + 1"), None);
    }

    #[test]
    fn comparisons_and_logic() {
        assert_eq!(condition("ny > 3 && ias <= 300"), Some(true));
        assert_eq!(condition("ny < 3 || ias == 300"), Some(true));
        assert_eq!(condition("!(ny > 3)"), Some(false));
        assert_eq!(condition("ny > 8"), Some(false));
        assert_eq!(eval("ny > 3"), None, "a condition is not a number");
        assert_eq!(condition("ny * 2"), None, "a number is not a condition");
    }

    #[test]
    fn logic_short_circuits_missing_values() {
        assert_eq!(condition("1 > 2 && missing > 0"), Some(false));
        assert_eq!(condition("1 < 2 || missing > 0"), Some(true));
        assert_eq!(condition("1 < 2 && missing > 0"), None);
    }

    #[test]
    fn division_and_domains() {
        assert_eq!(eval("1 / 0"), None);
        assert_eq!(eval("1 % 0"), None);
        assert_eq!(eval("sqrt(-1)"), None);
        assert_eq!(eval("sqrt(9)"), Some(3.0));
        assert_eq!(eval("clamp(5, 0, 3)"), Some(3.0));
        assert_eq!(eval("clamp(5, 3, 0)"), None);
        assert_eq!(eval("min(2, 5)"), Some(2.0));
        assert_eq!(eval("max(2, 5)"), Some(5.0));
        assert_eq!(eval("abs(-4)"), Some(4.0));
        assert_eq!(eval("round(2.6)"), Some(3.0));
    }

    #[test]
    fn variables_are_collected() {
        let expression = Expression::parse("ias * 3.6 + ny + ias").expect("parse");
        assert_eq!(expression.variables(), vec!["ias", "ny"]);
    }

    #[test]
    fn parse_errors_have_a_position() {
        assert!(Expression::parse("1 +").is_err());
        assert!(Expression::parse("1 = 1").is_err());
        assert!(Expression::parse("foo(1)").is_err());
        assert!(Expression::parse("2 3").is_err());
        assert!(Expression::parse("min(1)").is_err());
        let error = Expression::parse("1 +").expect_err("must fail");
        assert!(error.to_string().contains("at "));
    }
}
