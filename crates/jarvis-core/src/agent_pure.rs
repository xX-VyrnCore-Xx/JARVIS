//! Two pure tools for the agent: `clock.now` and `calc.eval`. They read nothing from the owner's computer,
//! touch no file, window or network, and cannot change anything: one reads the system clock, the other
//! evaluates a small arithmetic expression. A model is unreliable at both, so the core does them.

use std::time::{SystemTime, UNIX_EPOCH};

const WEEKDAYS: [&str; 7] = [
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
];

/// Days since 1970-01-01 to a civil date (proleptic Gregorian), after Howard Hinnant's algorithm.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// The text of an instant: ISO date and time in UTC, the weekday, and the unix seconds. UTC only: the
/// core does not guess the owner's time zone.
pub fn format_instant(unix_secs: i64) -> String {
    let days = unix_secs.div_euclid(86_400);
    let rem = unix_secs.rem_euclid(86_400);
    let (y, m, d) = civil(days);
    let wd = WEEKDAYS[days.rem_euclid(7) as usize];
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z ({wd}, UTC), unix {unix_secs}",
        rem / 3_600,
        rem % 3_600 / 60,
        rem % 60
    )
}

pub fn clock_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    format_instant(secs)
}

const MAX_EXPR: usize = 200;
const MAX_DEPTH: u32 = 32;

struct P<'a> {
    s: &'a [u8],
    i: usize,
    depth: u32,
}

impl P<'_> {
    fn ws(&mut self) {
        while self.s.get(self.i).is_some_and(u8::is_ascii_whitespace) {
            self.i += 1;
        }
    }
    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.s.get(self.i).copied()
    }
    fn expr(&mut self) -> Result<f64, &'static str> {
        let mut v = self.term()?;
        while let Some(c @ (b'+' | b'-')) = self.peek() {
            self.i += 1;
            let r = self.term()?;
            v = if c == b'+' { v + r } else { v - r };
        }
        Ok(v)
    }
    fn term(&mut self) -> Result<f64, &'static str> {
        let mut v = self.unary()?;
        while let Some(c @ (b'*' | b'/' | b'%')) = self.peek() {
            self.i += 1;
            let r = self.unary()?;
            v = match c {
                b'*' => v * r,
                b'/' => {
                    if r == 0.0 {
                        return Err("division by zero");
                    }
                    v / r
                }
                _ => {
                    if r == 0.0 {
                        return Err("division by zero");
                    }
                    v % r
                }
            };
        }
        Ok(v)
    }
    fn power(&mut self) -> Result<f64, &'static str> {
        let base = self.atom()?;
        if self.peek() == Some(b'^') {
            self.i += 1;
            let exp = self.unary()?; // right associative, and 2 ^ -1 is allowed
            return Ok(base.powf(exp));
        }
        Ok(base)
    }
    fn unary(&mut self) -> Result<f64, &'static str> {
        match self.peek() {
            Some(b'-') => {
                self.i += 1;
                Ok(-self.unary()?)
            }
            Some(b'+') => {
                self.i += 1;
                self.unary()
            }
            _ => self.power(),
        }
    }
    fn atom(&mut self) -> Result<f64, &'static str> {
        match self.peek() {
            Some(b'(') => {
                self.depth += 1;
                if self.depth > MAX_DEPTH {
                    return Err("too deeply nested");
                }
                self.i += 1;
                let v = self.expr()?;
                if self.peek() != Some(b')') {
                    return Err("a closing parenthesis is missing");
                }
                self.i += 1;
                self.depth -= 1;
                Ok(v)
            }
            Some(c) if c.is_ascii_digit() || c == b'.' => {
                let start = self.i;
                while self
                    .s
                    .get(self.i)
                    .is_some_and(|c| c.is_ascii_digit() || *c == b'.')
                {
                    self.i += 1;
                }
                std::str::from_utf8(&self.s[start..self.i])
                    .ok()
                    .and_then(|t| t.parse::<f64>().ok())
                    .ok_or("not a number")
            }
            Some(_) => Err("only numbers, + - * / % ^ and parentheses are allowed"),
            None => Err("the expression ends too soon"),
        }
    }
}

/// Evaluate `+ - * / % ^` and parentheses over decimal numbers. Nothing else is accepted: no names, no
/// functions, no assignment. The input is bounded, nesting is bounded, and a result that is not a finite
/// number is refused.
pub fn calc(expression: &str) -> Result<String, &'static str> {
    if expression.len() > MAX_EXPR {
        return Err("the expression is too long");
    }
    let mut p = P {
        s: expression.as_bytes(),
        i: 0,
        depth: 0,
    };
    let v = p.expr()?;
    if p.peek().is_some() {
        return Err("unexpected text after the expression");
    }
    if !v.is_finite() {
        return Err("the result is not a finite number");
    }
    if v == v.trunc() && v.abs() < 1e15 {
        Ok(format!("{}", v as i64))
    } else {
        Ok(format!("{v}"))
    }
}

#[cfg(test)]
mod tests {
    use super::{calc, format_instant};

    #[test]
    fn dates_and_weekdays_are_right() {
        assert_eq!(
            format_instant(0),
            "1970-01-01T00:00:00Z (Thursday, UTC), unix 0"
        );
        // 2000-02-29 12:34:56 UTC was a Tuesday; 2026-12-11 was a Friday.
        assert_eq!(
            format_instant(951_827_696),
            "2000-02-29T12:34:56Z (Tuesday, UTC), unix 951827696"
        );
        assert!(format_instant(1_796_990_400).starts_with("2026-12-11T12:00:00Z (Friday"));
        assert!(format_instant(-1).starts_with("1969-12-31T23:59:59Z (Wednesday"));
    }

    #[test]
    fn arithmetic_follows_the_usual_rules() {
        for (e, want) in [
            ("1 + 2 * 3", "7"),
            ("(1 + 2) * 3", "9"),
            ("2 ^ 3 ^ 2", "512"),
            ("-2 ^ 2", "-4"),
            ("2 ^ -1", "0.5"),
            ("10 / 4", "2.5"),
            ("10 % 4", "2"),
            ("0.1 + 0.2", "0.30000000000000004"),
            ("  7 ", "7"),
            ("--3", "3"),
        ] {
            assert_eq!(calc(e).as_deref(), Ok(want), "{e}");
        }
    }

    #[test]
    fn anything_else_is_refused() {
        for bad in [
            "",
            "1 +",
            "(1",
            "1)",
            "1 / 0",
            "1 % 0",
            "abs(3)",
            "x + 1",
            "1; 2",
            "1e3",
            "2 ^ 99999",
            "((((((((((((((((((((((((((((((((((1))))))))))))))))))))))))))))))))))",
            &"1+".repeat(200),
        ] {
            assert!(calc(bad).is_err(), "{bad}");
        }
    }
}
