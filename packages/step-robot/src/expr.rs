// SPDX-FileCopyrightText: 2026 Sequent Tech Inc <legal@sequentech.io>
// SPDX-License-Identifier: AGPL-3.0-only

//! A small evaluator for the Python expressions in `IF` conditions and `Evaluate`.
//!
//! Robot Framework evaluates these with Python. STEP's test data only needs
//! literals, `$name` variables, comparisons, `in`, `and`/`or`/`not`, indexing,
//! repetition with `*`, a few string methods, and `next()` over a generator
//! expression. Anything
//! else is an error naming the expression, never a silent guess.

use std::collections::HashMap;

use crate::value::Value;
use crate::vars::Variables;

/// Evaluates an expression after `${var}` references were replaced as text.
///
/// # Errors
/// When the expression uses syntax the evaluator does not support or a name is unknown.
pub fn evaluate(expression: &str, variables: &Variables) -> Result<Value, String> {
    let text = variables.replace_string(expression)?;
    let tokens = tokenize(&text).map_err(|error| fail(expression, &error))?;
    let mut parser = Parser {
        tokens,
        position: 0,
    };
    let tree = parser
        .expression()
        .map_err(|error| fail(expression, &error))?;
    if parser.position != parser.tokens.len() {
        return Err(fail(expression, "unexpected text after the expression"));
    }
    let mut scope = Env {
        variables,
        bound: HashMap::new(),
    };
    scope.eval(&tree).map_err(|error| fail(expression, &error))
}

fn fail(expression: &str, why: &str) -> String {
    format!("Evaluating expression '{expression}' failed: {why}")
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Str(String),
    Int(i64),
    Dollar(String),
    Name(String),
    Op(&'static str),
}

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0;
    while let Some(&character) = chars.get(index) {
        if character.is_whitespace() {
            index += 1;
            continue;
        }
        if character == '\'' || character == '"' {
            let quote = character;
            let mut value = String::new();
            index += 1;
            loop {
                match chars.get(index) {
                    None => return Err("unterminated string".into()),
                    Some('\\') => {
                        let escaped = chars.get(index + 1).copied().ok_or("unterminated string")?;
                        value.push(match escaped {
                            'n' => '\n',
                            't' => '\t',
                            other => other,
                        });
                        index += 2;
                    }
                    Some(&c) if c == quote => {
                        index += 1;
                        break;
                    }
                    Some(&c) => {
                        value.push(c);
                        index += 1;
                    }
                }
            }
            tokens.push(Token::Str(value));
            continue;
        }
        if character.is_ascii_digit() {
            let start = index;
            while chars.get(index).is_some_and(char::is_ascii_digit) {
                index += 1;
            }
            let digits: String = chars[start..index].iter().collect();
            tokens.push(Token::Int(digits.parse().map_err(|_| "number too large")?));
            continue;
        }
        if character == '$' || character.is_alphabetic() || character == '_' {
            let dollar = character == '$';
            if dollar {
                index += 1;
            }
            let start = index;
            while chars
                .get(index)
                .is_some_and(|c| c.is_alphanumeric() || *c == '_')
            {
                index += 1;
            }
            let name: String = chars[start..index].iter().collect();
            if name.is_empty() {
                return Err("'$' must be followed by a variable name".into());
            }
            tokens.push(if dollar {
                Token::Dollar(name)
            } else {
                Token::Name(name)
            });
            continue;
        }
        let two: String = chars[index..chars.len().min(index + 2)].iter().collect();
        let op = ["==", "!=", "<=", ">="].into_iter().find(|op| *op == two);
        if let Some(op) = op {
            tokens.push(Token::Op(op));
            index += 2;
            continue;
        }
        let op = match character {
            '(' => "(",
            ')' => ")",
            '[' => "[",
            ']' => "]",
            ',' => ",",
            '.' => ".",
            '<' => "<",
            '>' => ">",
            '-' => "-",
            '*' => "*",
            other => return Err(format!("unsupported character {other:?}")),
        };
        tokens.push(Token::Op(op));
        index += 1;
    }
    Ok(tokens)
}

#[derive(Debug, Clone)]
enum Node {
    Literal(Value),
    Variable(String),
    Bound(String),
    Tuple(Vec<Node>),
    Not(Box<Node>),
    And(Box<Node>, Box<Node>),
    Or(Box<Node>, Box<Node>),
    Compare(Box<Node>, &'static str, Box<Node>),
    Multiply(Box<Node>, Box<Node>),
    Index(Box<Node>, Box<Node>),
    Method(Box<Node>, String, Vec<Node>),
    Call(String, Vec<Node>),
    Generator {
        item: Box<Node>,
        name: String,
        source: Box<Node>,
        condition: Option<Box<Node>>,
    },
}

struct Parser {
    tokens: Vec<Token>,
    position: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.position)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.position).cloned();
        self.position += 1;
        token
    }

    fn eat_op(&mut self, op: &str) -> bool {
        if self.peek()
            == Some(&Token::Op(match op {
                "(" => "(",
                ")" => ")",
                "[" => "[",
                "]" => "]",
                "," => ",",
                "." => ".",
                _ => return false,
            }))
        {
            self.position += 1;
            true
        } else {
            false
        }
    }

    fn eat_name(&mut self, name: &str) -> bool {
        if matches!(self.peek(), Some(Token::Name(found)) if found == name) {
            self.position += 1;
            true
        } else {
            false
        }
    }

    fn expect_op(&mut self, op: &str) -> Result<(), String> {
        if self.eat_op(op) {
            Ok(())
        } else {
            Err(format!("expected '{op}'"))
        }
    }

    fn expression(&mut self) -> Result<Node, String> {
        let mut left = self.and()?;
        while self.eat_name("or") {
            left = Node::Or(Box::new(left), Box::new(self.and()?));
        }
        Ok(left)
    }

    fn and(&mut self) -> Result<Node, String> {
        let mut left = self.not()?;
        while self.eat_name("and") {
            left = Node::And(Box::new(left), Box::new(self.not()?));
        }
        Ok(left)
    }

    fn not(&mut self) -> Result<Node, String> {
        if self.eat_name("not") {
            return Ok(Node::Not(Box::new(self.not()?)));
        }
        self.comparison()
    }

    fn comparison(&mut self) -> Result<Node, String> {
        let left = self.product()?;
        let op = match self.peek() {
            Some(Token::Op(op)) if matches!(*op, "==" | "!=" | "<" | ">" | "<=" | ">=") => {
                let op = *op;
                self.position += 1;
                op
            }
            Some(Token::Name(name)) if name == "in" => {
                self.position += 1;
                "in"
            }
            Some(Token::Name(name)) if name == "not" => {
                if matches!(self.tokens.get(self.position + 1), Some(Token::Name(next)) if next == "in")
                {
                    self.position += 2;
                    "not in"
                } else {
                    return Ok(left);
                }
            }
            _ => return Ok(left),
        };
        let right = self.product()?;
        Ok(Node::Compare(Box::new(left), op, Box::new(right)))
    }

    /// `a * b * ...`, which binds tighter than a comparison.
    fn product(&mut self) -> Result<Node, String> {
        let mut left = self.postfix()?;
        while self.peek() == Some(&Token::Op("*")) {
            self.position += 1;
            left = Node::Multiply(Box::new(left), Box::new(self.postfix()?));
        }
        Ok(left)
    }

    fn postfix(&mut self) -> Result<Node, String> {
        let mut node = self.primary()?;
        loop {
            if self.eat_op(".") {
                let Some(Token::Name(method)) = self.next() else {
                    return Err("expected a method name".into());
                };
                self.expect_op("(")?;
                let args = self.arguments(")")?;
                node = Node::Method(Box::new(node), method, args);
            } else if self.eat_op("[") {
                let index = self.expression()?;
                self.expect_op("]")?;
                node = Node::Index(Box::new(node), Box::new(index));
            } else {
                return Ok(node);
            }
        }
    }

    fn arguments(&mut self, close: &str) -> Result<Vec<Node>, String> {
        let mut args = Vec::new();
        if self.eat_op(close) {
            return Ok(args);
        }
        loop {
            args.push(self.expression()?);
            if self.eat_op(close) {
                return Ok(args);
            }
            self.expect_op(",")?;
            if self.eat_op(close) {
                return Ok(args);
            }
        }
    }

    fn primary(&mut self) -> Result<Node, String> {
        match self.next() {
            Some(Token::Str(text)) => Ok(Node::Literal(Value::Str(text))),
            Some(Token::Int(number)) => Ok(Node::Literal(Value::Int(number))),
            Some(Token::Op("-")) => match self.next() {
                Some(Token::Int(number)) => Ok(Node::Literal(Value::Int(-number))),
                _ => Err("'-' must precede a number".into()),
            },
            Some(Token::Dollar(name)) => Ok(Node::Variable(name)),
            Some(Token::Name(name)) => match name.as_str() {
                "True" => Ok(Node::Literal(Value::Bool(true))),
                "False" => Ok(Node::Literal(Value::Bool(false))),
                "None" => Ok(Node::Literal(Value::None)),
                _ if self.eat_op("(") => Ok(Node::Call(name, self.arguments(")")?)),
                _ => Ok(Node::Bound(name)),
            },
            Some(Token::Op("(")) => {
                if self.eat_op(")") {
                    return Ok(Node::Tuple(Vec::new()));
                }
                let first = self.expression()?;
                if self.eat_name("for") {
                    let Some(Token::Name(name)) = self.next() else {
                        return Err("expected a loop name".into());
                    };
                    if !self.eat_name("in") {
                        return Err("expected 'in'".into());
                    }
                    let source = self.or_without_if()?;
                    let condition = if self.eat_name("if") {
                        Some(Box::new(self.expression()?))
                    } else {
                        None
                    };
                    self.expect_op(")")?;
                    return Ok(Node::Generator {
                        item: Box::new(first),
                        name,
                        source: Box::new(source),
                        condition,
                    });
                }
                if self.eat_op(")") {
                    return Ok(first);
                }
                let mut items = vec![first];
                while self.eat_op(",") {
                    if self.eat_op(")") {
                        return Ok(Node::Tuple(items));
                    }
                    items.push(self.expression()?);
                }
                self.expect_op(")")?;
                Ok(Node::Tuple(items))
            }
            Some(Token::Op("[")) => Ok(Node::Tuple(self.arguments("]")?)),
            other => Err(format!("unexpected {other:?}")),
        }
    }

    /// The source of a generator stops before its `if`.
    fn or_without_if(&mut self) -> Result<Node, String> {
        self.postfix()
    }
}

struct Env<'a> {
    variables: &'a Variables,
    bound: HashMap<String, Value>,
}

impl Env<'_> {
    fn eval(&mut self, node: &Node) -> Result<Value, String> {
        Ok(match node {
            Node::Literal(value) => value.clone(),
            Node::Variable(name) => self
                .variables
                .get(name)
                .ok_or_else(|| format!("variable '${name}' not found"))?,
            Node::Bound(name) => self
                .bound
                .get(name)
                .cloned()
                .ok_or_else(|| format!("name '{name}' is not defined"))?,
            Node::Tuple(items) => Value::List(
                items
                    .iter()
                    .map(|item| self.eval(item))
                    .collect::<Result<_, _>>()?,
            ),
            Node::Not(inner) => Value::Bool(!self.eval(inner)?.truthy()),
            Node::And(left, right) => {
                let left = self.eval(left)?;
                if left.truthy() {
                    self.eval(right)?
                } else {
                    left
                }
            }
            Node::Or(left, right) => {
                let left = self.eval(left)?;
                if left.truthy() {
                    left
                } else {
                    self.eval(right)?
                }
            }
            Node::Compare(left, op, right) => {
                let left = self.eval(left)?;
                let right = self.eval(right)?;
                Value::Bool(compare(&left, op, &right)?)
            }
            Node::Multiply(left, right) => {
                let left = self.eval(left)?;
                let right = self.eval(right)?;
                multiply(&left, &right)?
            }
            Node::Index(target, index) => {
                let target = self.eval(target)?;
                let index = self.eval(index)?;
                index_of(&target, &index)?
            }
            Node::Method(target, method, args) => {
                let target = self.eval(target)?;
                let args: Vec<Value> = args
                    .iter()
                    .map(|arg| self.eval(arg))
                    .collect::<Result<_, _>>()?;
                method_of(&target, method, &args)?
            }
            Node::Call(name, args) => match (name.as_str(), args.as_slice()) {
                ("next", [source, default]) => {
                    let source = self.eval(source)?;
                    match source {
                        Value::List(items) if !items.is_empty() => {
                            items.into_iter().next().unwrap_or(Value::None)
                        }
                        Value::List(_) => self.eval(default)?,
                        other => {
                            return Err(format!("next() needs an iterator, not {}", other.repr()))
                        }
                    }
                }
                ("len", [source]) => match self.eval(source)? {
                    Value::Str(text) => {
                        Value::Int(i64::try_from(text.chars().count()).unwrap_or(i64::MAX))
                    }
                    Value::List(items) => {
                        Value::Int(i64::try_from(items.len()).unwrap_or(i64::MAX))
                    }
                    Value::Dict(items) => {
                        Value::Int(i64::try_from(items.len()).unwrap_or(i64::MAX))
                    }
                    other => return Err(format!("len() of {}", other.repr())),
                },
                ("int", [source]) => {
                    let text = self.eval(source)?.to_robot_string();
                    Value::Int(
                        text.trim()
                            .parse()
                            .map_err(|_| format!("invalid literal for int(): {text:?}"))?,
                    )
                }
                ("str", [source]) => Value::Str(self.eval(source)?.to_robot_string()),
                _ => return Err(format!("the function {name}() is not supported")),
            },
            Node::Generator {
                item,
                name,
                source,
                condition,
            } => {
                let Value::List(items) = self.eval(source)? else {
                    return Err("a generator needs a list to iterate".into());
                };
                let previous = self.bound.get(name).cloned();
                let mut out = Vec::new();
                for value in items {
                    self.bound.insert(name.clone(), value);
                    let keep = match condition {
                        Some(condition) => self.eval(condition)?.truthy(),
                        None => true,
                    };
                    if keep {
                        out.push(self.eval(item)?);
                    }
                }
                match previous {
                    Some(value) => self.bound.insert(name.clone(), value),
                    None => self.bound.remove(name),
                };
                Value::List(out)
            }
        })
    }
}

/// Python's `*` on integers, and a string or list repeated an integer number of times.
fn multiply(left: &Value, right: &Value) -> Result<Value, String> {
    let repeat = |count: i64| usize::try_from(count).unwrap_or(0);
    Ok(match (left, right) {
        (Value::Int(a), Value::Int(b)) => Value::Int(
            a.checked_mul(*b)
                .ok_or_else(|| "integer multiplication overflows".to_string())?,
        ),
        (Value::Str(text), Value::Int(count)) | (Value::Int(count), Value::Str(text)) => {
            Value::Str(text.repeat(repeat(*count)))
        }
        (Value::List(items), Value::Int(count)) | (Value::Int(count), Value::List(items)) => {
            Value::List(
                std::iter::repeat_n(items.iter().cloned(), repeat(*count))
                    .flatten()
                    .collect(),
            )
        }
        (left, right) => {
            return Err(format!(
                "unsupported operand types for *: {} and {}",
                left.repr(),
                right.repr()
            ))
        }
    })
}

fn compare(left: &Value, op: &str, right: &Value) -> Result<bool, String> {
    match op {
        "==" => Ok(left.python_eq(right)),
        "!=" => Ok(!left.python_eq(right)),
        "in" | "not in" => {
            let found = match right {
                Value::List(items) => items.iter().any(|item| item.python_eq(left)),
                Value::Dict(items) => items.contains_key(&left.to_robot_string()),
                Value::Str(text) => match left {
                    Value::Str(needle) => text.contains(needle.as_str()),
                    other => {
                        return Err(format!(
                            "'in <string>' requires string as left operand, not {}",
                            other.repr()
                        ))
                    }
                },
                other => return Err(format!("argument of type {} is not iterable", other.repr())),
            };
            Ok(if op == "in" { found } else { !found })
        }
        _ => {
            let ordering = match (left, right) {
                (Value::Int(a), Value::Int(b)) => a.cmp(b),
                (Value::Str(a), Value::Str(b)) => a.cmp(b),
                _ => return Err(format!("cannot order {} and {}", left.repr(), right.repr())),
            };
            Ok(match op {
                "<" => ordering.is_lt(),
                ">" => ordering.is_gt(),
                "<=" => ordering.is_le(),
                _ => ordering.is_ge(),
            })
        }
    }
}

fn index_of(target: &Value, index: &Value) -> Result<Value, String> {
    let position = |length: usize| -> Result<usize, String> {
        let Value::Int(index) = index else {
            return Err(format!("indices must be integers, not {}", index.repr()));
        };
        let length = i64::try_from(length).unwrap_or(i64::MAX);
        let resolved = if *index < 0 { length + index } else { *index };
        usize::try_from(resolved)
            .ok()
            .filter(|resolved| i64::try_from(*resolved).unwrap_or(i64::MAX) < length)
            .ok_or_else(|| "index out of range".to_string())
    };
    match target {
        Value::List(items) => Ok(items[position(items.len())?].clone()),
        Value::Str(text) => {
            let chars: Vec<char> = text.chars().collect();
            Ok(Value::Str(chars[position(chars.len())?].to_string()))
        }
        Value::Dict(items) => items
            .get(&index.to_robot_string())
            .cloned()
            .ok_or_else(|| format!("KeyError: {}", index.repr())),
        other => Err(format!("{} is not subscriptable", other.repr())),
    }
}

fn method_of(target: &Value, method: &str, args: &[Value]) -> Result<Value, String> {
    let Value::Str(text) = target else {
        return Err(format!(
            "the method {method}() is only supported on strings, not {}",
            target.repr()
        ));
    };
    let arg = |index: usize| args.get(index).and_then(Value::as_str);
    Ok(match (method, args.len()) {
        ("startswith", 1) => {
            Value::Bool(text.starts_with(arg(0).ok_or("startswith() needs a string")?))
        }
        ("endswith", 1) => Value::Bool(text.ends_with(arg(0).ok_or("endswith() needs a string")?)),
        ("split", 0) => Value::List(text.split_whitespace().map(Value::str).collect()),
        ("split", 1) => {
            let separator = arg(0).ok_or("split() needs a string")?;
            if separator.is_empty() {
                return Err("empty separator".into());
            }
            Value::List(text.split(separator).map(Value::str).collect())
        }
        ("strip", 0) => Value::Str(text.trim().to_string()),
        ("lower", 0) => Value::Str(text.to_lowercase()),
        ("upper", 0) => Value::Str(text.to_uppercase()),
        _ => {
            return Err(format!(
                "the method {method}() with {} arguments is not supported",
                args.len()
            ))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(name: &str, value: &str) -> Variables {
        let mut variables = Variables::default();
        variables.global.set(name, Value::str(value));
        variables
    }

    fn truthy(expression: &str, variables: &Variables) -> bool {
        evaluate(expression, variables).expect("evaluates").truthy()
    }

    #[test]
    fn conditions_used_by_the_test_data() {
        let variables = with("paper", "approved PAPER");
        assert!(truthy("$paper.startswith('approved')", &variables));
        assert!(!truthy("$paper == 'none'", &variables));
        assert!(truthy("$paper != 'none'", &variables));
        assert!(truthy(r#""${paper}" == "approved PAPER""#, &variables));
        assert!(truthy("$paper", &variables));
        assert!(!truthy(
            "$paper.startswith('disapproved') and $paper",
            &variables
        ));
    }

    #[test]
    fn evaluate_expressions_used_by_the_test_data() {
        let variables = with("paper", "approved POSTAL sheet");
        let channel = evaluate(
            "next((word for word in $paper.split() if word in ('PAPER', 'POSTAL', 'IN_PERSON')), 'PAPER')",
            &variables,
        )
        .expect("evaluates");
        assert_eq!(channel.to_robot_string(), "POSTAL");
        let none = with("paper", "approved");
        let channel = evaluate(
            "next((word for word in $paper.split() if word in ('PAPER', 'POSTAL', 'IN_PERSON')), 'PAPER')",
            &none,
        )
        .expect("evaluates");
        assert_eq!(channel.to_robot_string(), "PAPER");
        let south = with("south", "North, 7 ballots, more");
        let count = evaluate("$south.split(', ')[1].split()[0]", &south).expect("evaluates");
        assert_eq!(count.to_robot_string(), "7");
    }

    #[test]
    fn a_repeated_string_is_built_as_python_does() {
        // slates.robot `Evaluate    "A" * 121`; publication_stack.robot `${{'a' * 121}}`.
        let variables = Variables::default();
        let text = evaluate(r#""A" * 121"#, &variables).expect("evaluates");
        assert_eq!(text.to_robot_string(), "A".repeat(121));
        let text = evaluate("3 * 'ab'", &variables).expect("evaluates");
        assert_eq!(text.to_robot_string(), "ababab");
        assert_eq!(
            evaluate("'x' * 0", &variables)
                .expect("evaluates")
                .to_robot_string(),
            ""
        );
        assert!(truthy("len('d' * 1001) == 1001", &variables));
        assert!(truthy("2 * 3 == 6", &variables));
        assert!(evaluate("'a' * 'b'", &variables).is_err());
    }

    #[test]
    fn unsupported_syntax_is_an_error() {
        let variables = Variables::default();
        assert!(evaluate("__import__('os')", &variables).is_err());
        assert!(evaluate("1 + 1", &variables).is_err());
    }
}
