//! The arithmetic the launcher and Calculator share. To [`evaluate`] an expression needs an
//! operator between two operands or a function call: `42`, `2024-10-06` and `file-1` are not one.
//! `^` binds tightest and to the right, under a unary minus (`-2^2` is -4).

use crate::i18n::Separators;

pub fn answer(text: &str) -> Option<String> {
    evaluate(text).map(format)
}

pub fn evaluate(text: &str) -> Option<f64> {
    parse(text).and_then(|(v, ops)| (ops > 0).then_some(v))
}

/// The finite value of `text`, a plain number included: what Calculator's `=` shows and the
/// amount in front of a unit.
pub fn value(text: &str) -> Option<f64> {
    parse(text).map(|(v, _)| v)
}

/// Why an expression has no finite value, named by the first operation on finite operands
/// that left them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// A division by zero, or zero to a negative power.
    DivideByZero,
    Overflow,
    Invalid,
}

/// The finite value of `text`, a plain number included, or why it has none; None when it does
/// not parse.
pub fn checked_value(text: &str) -> Option<Result<f64, Fault>> {
    let mut p = Parser::new(text)?;
    let v = p.expr()?;
    (p.at == p.tokens.len()).then_some(match p.fault {
        _ if v.is_finite() => Ok(v),
        Some(f) => Err(f),
        None => Err(Fault::Invalid),
    })
}

/// The finite value of `text` and how many operators and calls it took.
fn parse(text: &str) -> Option<(f64, usize)> {
    parse_any(text).filter(|(v, _)| v.is_finite())
}

fn parse_any(text: &str) -> Option<(f64, usize)> {
    let mut p = Parser::new(text)?;
    let v = p.expr()?;
    (p.at == p.tokens.len()).then_some((v, p.ops))
}

/// `text` with the locale's `seps` read as the calculator does: a group separator before
/// exactly three digits in a number's whole part is dropped (never after a lone leading 0),
/// and the decimal separator, a point or a comma anywhere else is the point. None when a
/// number then holds two points ("1.234,5" read with English separators).
pub fn ungrouped(text: &str, seps: &Separators) -> Option<String> {
    let one = |s: &str| {
        let mut c = s.chars();
        c.next().filter(|_| c.next().is_none())
    };
    let (group, decimal) = (one(&seps.group), one(&seps.decimal));
    let chars: Vec<char> = text.chars().collect();
    let digit = |j: usize| chars.get(j).is_some_and(char::is_ascii_digit);
    let mut out = String::with_capacity(text.len());
    let mut in_fraction = false;
    let mut whole = String::new();
    let mut grouped = false;
    for (i, &c) in chars.iter().enumerate() {
        let point = Some(c) == decimal || matches!(c, '.' | ',');
        if Some(c) != group && !point {
            if c.is_ascii_digit() {
                if !in_fraction {
                    whole.push(c);
                }
            } else {
                (in_fraction, grouped) = (false, false);
                whole.clear();
            }
            out.push(c);
            continue;
        }
        let groups = Some(c) == group
            && !in_fraction
            && (grouped || ((1..=3).contains(&whole.len()) && whole != "0"))
            && (1..=3).all(|k| digit(i + k))
            && !digit(i + 4);
        if groups {
            grouped = true;
            continue;
        }
        if in_fraction {
            return None;
        }
        in_fraction = true;
        out.push('.');
    }
    Some(out)
}

/// `text`, which writes the point as `.`, with the decimal separator of `seps` in its place.
pub fn with_decimal(text: &str, seps: &Separators) -> String {
    text.replace('.', &seps.decimal)
}

/// `a op b` for `op` one of `+ - * / % ^` (`%` is the remainder); NaN for any other `op`.
pub fn apply(op: char, a: f64, b: f64) -> f64 {
    match op {
        '+' => a + b,
        '-' => a - b,
        '*' => a * b,
        '/' => a / b,
        '%' => a % b,
        '^' => a.powf(b),
        _ => f64::NAN,
    }
}

/// `v` to 12 significant digits, without trailing zeros; tiny values, and values past
/// [`EXACT_MAX`] whose last digits an f64 cannot hold, in exponent form.
pub fn format(v: f64) -> String {
    format_sig(v, 12)
}

/// 2^53: every whole number up to it is exact in an f64, written out in full.
const EXACT_MAX: f64 = 9_007_199_254_740_992.0;

/// `v` to `sig` significant digits, as `format`.
pub fn format_sig(v: f64, sig: usize) -> String {
    if v == 0.0 {
        return "0".into();
    }
    let digits = sig as i32 - (v.abs().log10().floor() as i32 + 1);
    let r = if (0..=300).contains(&digits) {
        let m = 10f64.powi(digits);
        (v * m).round() / m
    } else {
        v
    };
    if r == 0.0 {
        return "0".into();
    }
    if r.abs() > EXACT_MAX || r.abs() < 1e-6 {
        let s = format!("{:.*e}", sig - 1, r);
        let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
        let m = m.trim_end_matches('0').trim_end_matches('.');
        format!("{m}e{e}")
    } else {
        format!("{r}")
    }
}

#[derive(Clone, Copy)]
enum Tok {
    Num(f64),
    Op(char),
    Open,
    Close,
    Func(fn(f64) -> f64),
}

fn tokenize(text: &str) -> Option<Vec<Tok>> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            ' ' | '\t' => i += 1,
            '0'..='9' | '.' => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                    i += 1;
                }
                let s: String = chars[start..i].iter().collect();
                // "06", "007": a date or a version, not a number.
                let b = s.as_bytes();
                if b.len() > 1 && b[0] == b'0' && b[1].is_ascii_digit() {
                    return None;
                }
                out.push(Tok::Num(s.parse().ok()?));
            }
            '*' if chars.get(i + 1) == Some(&'*') => {
                out.push(Tok::Op('^'));
                i += 2;
            }
            '+' | '-' | '*' | '/' | '%' | '^' => {
                out.push(Tok::Op(c));
                i += 1;
            }
            '×' => {
                out.push(Tok::Op('*'));
                i += 1;
            }
            '÷' => {
                out.push(Tok::Op('/'));
                i += 1;
            }
            '(' => {
                out.push(Tok::Open);
                i += 1;
            }
            ')' => {
                out.push(Tok::Close);
                i += 1;
            }
            c if c.is_ascii_alphabetic() => {
                let start = i;
                while i < chars.len() && chars[i].is_ascii_alphabetic() {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect::<String>().to_lowercase();
                out.push(match word.as_str() {
                    "pi" => Tok::Num(std::f64::consts::PI),
                    "e" => Tok::Num(std::f64::consts::E),
                    "sqrt" => Tok::Func(f64::sqrt),
                    "abs" => Tok::Func(f64::abs),
                    "ln" => Tok::Func(f64::ln),
                    "log" => Tok::Func(f64::log10),
                    "sin" => Tok::Func(f64::sin),
                    "cos" => Tok::Func(f64::cos),
                    "tan" => Tok::Func(f64::tan),
                    _ => return None,
                });
            }
            _ => return None,
        }
    }
    Some(out)
}

struct Parser {
    tokens: Vec<Tok>,
    at: usize,
    ops: usize,
    fault: Option<Fault>,
}

impl Parser {
    fn new(text: &str) -> Option<Parser> {
        Some(Parser {
            tokens: tokenize(text)?,
            at: 0,
            ops: 0,
            fault: None,
        })
    }

    /// `a op b`, noting the fault when it is the first operation to leave the finite numbers.
    fn apply(&mut self, op: char, a: f64, b: f64) -> f64 {
        let v = apply(op, a, b);
        if self.fault.is_none() && !v.is_finite() && a.is_finite() && b.is_finite() {
            self.fault = Some(match op {
                '/' | '%' if b == 0.0 => Fault::DivideByZero,
                '^' if a == 0.0 && b < 0.0 => Fault::DivideByZero,
                _ if v.is_infinite() => Fault::Overflow,
                _ => Fault::Invalid,
            });
        }
        v
    }

    fn peek(&self) -> Option<Tok> {
        self.tokens.get(self.at).copied()
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.peek();
        self.at += 1;
        t
    }

    /// expr := term (('+' | '-') term)*
    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        while let Some(Tok::Op(op @ ('+' | '-'))) = self.peek() {
            self.at += 1;
            self.ops += 1;
            let r = self.term()?;
            v = self.apply(op, v, r);
        }
        Some(v)
    }

    /// term := unary (('*' | '/' | '%') unary)*
    fn term(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        while let Some(Tok::Op(op @ ('*' | '/' | '%'))) = self.peek() {
            self.at += 1;
            self.ops += 1;
            let r = self.unary()?;
            v = self.apply(op, v, r);
        }
        Some(v)
    }

    /// unary := ('-' | '+') unary | power
    fn unary(&mut self) -> Option<f64> {
        match self.peek() {
            Some(Tok::Op('-')) => {
                self.at += 1;
                Some(-self.unary()?)
            }
            Some(Tok::Op('+')) => {
                self.at += 1;
                self.unary()
            }
            _ => self.power(),
        }
    }

    /// power := atom ('^' unary)?
    fn power(&mut self) -> Option<f64> {
        let base = self.atom()?;
        if matches!(self.peek(), Some(Tok::Op('^'))) {
            self.at += 1;
            self.ops += 1;
            let exp = self.unary()?;
            return Some(self.apply('^', base, exp));
        }
        Some(base)
    }

    /// atom := number | '(' expr ')' | func '(' expr ')'
    fn atom(&mut self) -> Option<f64> {
        match self.next()? {
            Tok::Num(v) => Some(v),
            Tok::Open => {
                let v = self.expr()?;
                matches!(self.next()?, Tok::Close).then_some(v)
            }
            Tok::Func(f) => {
                if !matches!(self.next()?, Tok::Open) {
                    return None;
                }
                let v = self.expr()?;
                if !matches!(self.next()?, Tok::Close) {
                    return None;
                }
                self.ops += 1;
                Some(f(v))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precedence_associativity_and_unary_minus() {
        assert_eq!(evaluate("2+3*4"), Some(14.0));
        assert_eq!(evaluate("(2+3)*4"), Some(20.0));
        assert_eq!(evaluate("10 - 4 - 3"), Some(3.0), "left to right");
        assert_eq!(evaluate("2^3^2"), Some(512.0), "^ to the right");
        assert_eq!(evaluate("-2^2"), Some(-4.0), "^ under the minus");
        assert_eq!(evaluate("2^-1"), Some(0.5));
        assert_eq!(evaluate("-(3-5)*2"), Some(4.0));
        assert_eq!(evaluate("7 % 3"), Some(1.0));
        assert_eq!(evaluate("1.5*.5"), Some(0.75));
        assert_eq!(evaluate("6 × 7"), Some(42.0));
        assert_eq!(evaluate("9 ÷ 3"), Some(3.0));
        assert_eq!(evaluate("2**10"), Some(1024.0));
    }

    #[test]
    fn functions_and_constants() {
        assert_eq!(evaluate("sqrt(16)"), Some(4.0));
        assert_eq!(evaluate("sqrt(9)+1"), Some(4.0));
        assert_eq!(evaluate("abs(-3)"), Some(3.0));
        assert_eq!(evaluate("log(1000)"), Some(3.0));
        assert_eq!(answer("2*pi"), Some("6.28318530718".into()));
        assert_eq!(evaluate("sqrt 16"), None, "the argument is in parentheses");
    }

    #[test]
    fn a_plain_number_or_a_name_is_no_expression() {
        for text in [
            "",
            "42",
            "-5",
            "(7)",
            "3.14",
            "2024-10-06",
            "1.2.3",
            "file-1",
            "notes.txt",
            "e",
            "pi",
            "2+",
            "(2+3",
            "2+3)",
            "2 3",
            "1,5+2",
            "x*2",
        ] {
            assert_eq!(evaluate(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_value_that_is_not_finite_has_no_answer() {
        assert_eq!(evaluate("1/0"), None);
        assert_eq!(evaluate("sqrt(-1)"), None);
        assert_eq!(evaluate("0/0"), None);
    }

    #[test]
    fn answers_lose_float_noise_and_trailing_zeros() {
        assert_eq!(answer("2+3*4").as_deref(), Some("14"));
        assert_eq!(answer("0.1+0.2").as_deref(), Some("0.3"));
        assert_eq!(answer("1/3").as_deref(), Some("0.333333333333"));
        assert_eq!(answer("-7/2").as_deref(), Some("-3.5"));
        assert_eq!(answer("1-1").as_deref(), Some("0"));
        assert_eq!(answer("2^70").as_deref(), Some("1.18059162072e21"));
        assert_eq!(answer("1/2^30").as_deref(), Some("9.31322574615e-10"));
        assert_eq!(answer("10^15").as_deref(), Some("1000000000000000"));
        assert_eq!(answer("2^53").as_deref(), Some("9007199254740992"));
        assert_eq!(
            answer("99999999*99999999").as_deref(),
            Some("9.9999998e15"),
            "past 2^53 the last digit is lost, so no whole number is written"
        );
    }
}
