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

/// A plain number counts too, unlike in [`evaluate`].
pub fn value(text: &str) -> Option<f64> {
    parse(text).map(|(v, _)| v)
}

/// Named by the first operation on finite operands that left the finite numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Zero to a negative power, too.
    DivideByZero,
    Overflow,
    Invalid,
}

/// `a` `op` `b` for finite operands.
pub fn checked(op: char, a: f64, b: f64) -> Result<f64, Fault> {
    let v = apply(op, a, b);
    match op {
        _ if v.is_finite() => Ok(v),
        '/' | '%' if b == 0.0 => Err(Fault::DivideByZero),
        '^' if a == 0.0 && b < 0.0 => Err(Fault::DivideByZero),
        _ if v.is_infinite() => Err(Fault::Overflow),
        _ => Err(Fault::Invalid),
    }
}

/// A plain number counts; None when `text` does not parse.
pub fn checked_value(text: &str) -> Option<Result<f64, Fault>> {
    let mut p = Parser::new(text)?;
    let v = p.expr()?;
    (p.at == p.tokens.len()).then_some(match p.fault {
        _ if v.is_finite() => Ok(v),
        Some(f) => Err(f),
        None => Err(Fault::Invalid),
    })
}

/// The value and how many operators and calls it took.
fn parse(text: &str) -> Option<(f64, usize)> {
    parse_any(text).filter(|(v, _)| v.is_finite())
}

fn parse_any(text: &str) -> Option<(f64, usize)> {
    let mut p = Parser::new(text)?;
    let v = p.expr()?;
    (p.at == p.tokens.len()).then_some((v, p.ops))
}

/// `text` without the group separators of the locale's `seps` (any space, where that is a space);
/// any other comma or point is the point. None for a second point or a stray group separator.
pub fn ungrouped(text: &str, seps: &Separators) -> Option<String> {
    let one = |s: &str| {
        let mut c = s.chars();
        c.next().filter(|_| c.next().is_none())
    };
    let (group, decimal) = (one(&seps.group), one(&seps.decimal));
    let chars: Vec<char> = text.chars().collect();
    let space = |c: char| matches!(c, ' ' | '\u{a0}' | '\u{2009}' | '\u{202f}');
    let groups = |c: char| Some(c) == group || (space(c) && group.is_some_and(space));
    let digits = |from: usize| chars[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut out = String::with_capacity(text.len());
    let mut in_fraction = false;
    let mut whole = String::new();
    let mut grouped = false;
    for (i, &c) in chars.iter().enumerate() {
        let point = Some(c) == decimal || matches!(c, '.' | ',');
        if !groups(c) && !point {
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
        let next = digits(i + 1);
        let more = chars.get(i + 1 + next).is_some_and(|&c| groups(c)) && digits(i + 2 + next) > 0;
        if groups(c)
            && !in_fraction
            && (grouped || ((1..=3).contains(&whole.len()) && whole != "0"))
            && (next == seps.sizes.0 || (more && next == seps.sizes.1))
        {
            grouped = true;
            continue;
        }
        if !point {
            if !space(c) {
                return None;
            }
            (in_fraction, grouped) = (false, false);
            whole.clear();
            out.push(' ');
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

pub fn with_decimal(text: &str, seps: &Separators) -> String {
    text.replace('.', &seps.decimal)
}

/// `%` is the remainder; an unknown `op` gives NaN.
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

/// 12 significant digits without trailing zeros; tiny values and those past [`EXACT_MAX`] take
/// exponent form.
pub fn format(v: f64) -> String {
    format_sig(v, 12)
}

/// 2^53: every whole number up to it is exact in an f64.
const EXACT_MAX: f64 = 9_007_199_254_740_992.0;

pub fn format_sig(v: f64, sig: usize) -> String {
    if v == 0.0 {
        return "0".into();
    }
    let digits = (sig as i32 - (v.abs().log10().floor() as i32 + 1)).max(0);
    let r = if digits <= 300 {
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
        Some(Parser { tokens: tokenize(text)?, at: 0, ops: 0, fault: None })
    }

    fn apply(&mut self, op: char, a: f64, b: f64) -> f64 {
        let v = apply(op, a, b);
        if self.fault.is_none() && a.is_finite() && b.is_finite() {
            self.fault = checked(op, a, b).err();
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
    fn numbers_group_as_the_locale_writes_them() {
        let france = Separators::new("\u{202f}", ",");
        let india = Separators { sizes: (3, 2), ..Separators::new(",", ".") };
        let swiss = Separators::new("\u{2019}", ".");
        for (seps, sum, answer) in [
            (&france, "12\u{202f}+\u{202f}5", Some("17")),
            (&france, "1 234+1", Some("1235")),
            (&france, "1\u{a0}234+1", Some("1235")),
            (&france, "1\u{2009}234+1", Some("1235")),
            (&france, "1\u{202f}234\u{202f}567 + 0,5", Some("1234567.5")),
            (&france, "2 3", None),
            (&france, "2 3+1", None),
            (&india, "12,34,567+1", Some("1234568")),
            (&india, "1,234,567+1", Some("1234568")),
            (&india, "12,34+1", Some("13.34")),
            (&swiss, "1\u{2019}234+1", Some("1235")),
            (&swiss, "1\u{2019}2+1", None),
        ] {
            assert_eq!(
                ungrouped(sum, seps).and_then(|s| super::answer(&s)).as_deref(),
                answer,
                "{sum}"
            );
        }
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
        assert_eq!(answer("10^13/3").as_deref(), Some("3333333333333"));
        assert_eq!(answer("10^15").as_deref(), Some("1000000000000000"));
        assert_eq!(answer("2^53").as_deref(), Some("9007199254740992"));
        assert_eq!(
            answer("99999999*99999999").as_deref(),
            Some("9.9999998e15"),
            "past 2^53 the last digit is lost, so no whole number is written"
        );
    }
}
