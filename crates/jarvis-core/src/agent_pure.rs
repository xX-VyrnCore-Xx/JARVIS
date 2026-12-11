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

/// Parse `YYYY-MM-DDTHH:MM[:SS](Z|+HH:MM|-HH:MM)` into unix milliseconds. Nothing else is accepted, so a
/// model cannot slip in a vague time that the core would have to guess.
pub fn parse_rfc3339(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if !s.is_ascii() || b.len() < 17 {
        return None;
    }
    let num = |a: usize, z: usize| -> Option<i64> {
        let t = s.get(a..z)?;
        t.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| t.parse().ok())?
    };
    if b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' {
        return None;
    }
    let (y, mo, d, h, mi) = (
        num(0, 4)?,
        num(5, 7)?,
        num(8, 10)?,
        num(11, 13)?,
        num(14, 16)?,
    );
    let (sec, rest) = if b[16] == b':' {
        (num(17, 19)?, s.get(19..)?)
    } else {
        (0, s.get(16..)?)
    };
    let off = match rest {
        "Z" => 0,
        r if r.len() == 6
            && (r.starts_with('+') || r.starts_with('-'))
            && r.as_bytes()[3] == b':' =>
        {
            let v = num_in(r, 1, 3)? * 60 + num_in(r, 4, 6)?;
            if r.starts_with('+') {
                v
            } else {
                -v
            }
        }
        _ => return None,
    };
    if !(1970..=2200).contains(&y)
        || !(1..=12).contains(&mo)
        || !(1..=31).contains(&d)
        || h > 23
        || mi > 59
        || sec > 59
    {
        return None;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let dim = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ][(mo - 1) as usize];
    if d > dim {
        return None;
    }
    // Days from civil, after Howard Hinnant's algorithm.
    let (yy, mm) = if mo <= 2 {
        (y - 1, mo + 9)
    } else {
        (y, mo - 3)
    };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * mm + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 86_400 + h * 3_600 + mi * 60 + sec) - off * 60) * 1_000)
}

fn num_in(s: &str, a: usize, z: usize) -> Option<i64> {
    let t = s.get(a..z)?;
    t.bytes()
        .all(|c| c.is_ascii_digit())
        .then(|| t.parse().ok())?
}

/// Longest pattern accepted by `regex.test`.
pub const MAX_PATTERN: usize = 500;

/// Test a regular expression against a text and list the first matches. The `regex` crate matches in time
/// linear in the text (no backtracking), the pattern and the compiled size are capped, and a text over
/// `MAX_TEXT` is refused, so a hostile pattern cannot hang or exhaust the core.
pub fn regex_test(pattern: &str, text: &str) -> Result<String, String> {
    if pattern.is_empty() || pattern.len() > MAX_PATTERN {
        return Err(format!("the pattern must be 1 to {MAX_PATTERN} characters"));
    }
    if text.len() > MAX_TEXT {
        return Err("the text is too long to search".into());
    }
    let re = regex::RegexBuilder::new(pattern)
        .size_limit(1 << 20)
        .dfa_size_limit(1 << 20)
        .build()
        .map_err(|_| "the pattern is not a valid or supported regular expression".to_string())?;
    let all: Vec<&str> = re.find_iter(text).map(|m| m.as_str()).collect();
    if all.is_empty() {
        return Ok("0 matches".into());
    }
    let shown: Vec<String> = all.iter().take(10).map(|m| format!("{m:?}")).collect();
    let more = if all.len() > 10 { ", ..." } else { "" };
    Ok(format!("{} matches: {}{more}", all.len(), shown.join(", ")))
}

/// Size of a text: characters, words, lines and bytes. A model cannot count reliably, the core can.
pub fn text_stats(text: &str) -> String {
    let words = text.split_whitespace().count();
    let lines = if text.is_empty() {
        0
    } else {
        text.lines().count()
    };
    format!(
        "characters {}, words {words}, lines {lines}, bytes {}",
        text.chars().count(),
        text.len()
    )
}

/// Longest input accepted by `text.stats`; a bigger text is refused, not counted by guess.
pub const MAX_TEXT: usize = 200_000;

/// (name, kind, factor to the base unit). Temperature is handled apart.
const UNITS: &[(&str, &str, f64)] = &[
    ("mm", "length", 0.001),
    ("cm", "length", 0.01),
    ("m", "length", 1.0),
    ("km", "length", 1000.0),
    ("in", "length", 0.0254),
    ("ft", "length", 0.3048),
    ("yd", "length", 0.9144),
    ("mi", "length", 1609.344),
    ("mg", "mass", 0.000_001),
    ("g", "mass", 0.001),
    ("kg", "mass", 1.0),
    ("oz", "mass", 0.028_349_523_125),
    ("lb", "mass", 0.453_592_37),
    ("ml", "volume", 0.001),
    ("l", "volume", 1.0),
    ("gal", "volume", 3.785_411_784),
    ("s", "time", 1.0),
    ("min", "time", 60.0),
    ("h", "time", 3600.0),
    ("d", "time", 86_400.0),
    ("b", "data", 1.0),
    ("kb", "data", 1000.0),
    ("mb", "data", 1_000_000.0),
    ("gb", "data", 1_000_000_000.0),
    ("tb", "data", 1_000_000_000_000.0),
    ("kib", "data", 1024.0),
    ("mib", "data", 1_048_576.0),
    ("gib", "data", 1_073_741_824.0),
];

fn to_celsius(v: f64, unit: &str) -> Option<f64> {
    match unit {
        "c" => Some(v),
        "f" => Some((v - 32.0) * 5.0 / 9.0),
        "k" => Some(v - 273.15),
        _ => None,
    }
}

fn from_celsius(c: f64, unit: &str) -> Option<f64> {
    match unit {
        "c" => Some(c),
        "f" => Some(c * 9.0 / 5.0 + 32.0),
        "k" => Some(c + 273.15),
        _ => None,
    }
}

/// Convert a number between two units of the same kind (length, mass, volume, time, data, temperature).
/// Units are matched case-insensitively; anything unknown or of a different kind is refused.
pub fn unit_convert(value: f64, from: &str, to: &str) -> Result<String, &'static str> {
    if !value.is_finite() {
        return Err("the value must be a finite number");
    }
    let (f, t) = (from.trim().to_lowercase(), to.trim().to_lowercase());
    let out = if let (Some(c), true) = (to_celsius(value, &f), from_celsius(0.0, &t).is_some()) {
        from_celsius(c, &t).ok_or("unknown unit")?
    } else {
        let find = |u: &str| UNITS.iter().find(|x| x.0 == u);
        let (Some(a), Some(b)) = (find(&f), find(&t)) else {
            return Err("unknown unit: use mm cm m km in ft yd mi, mg g kg oz lb, ml l gal, s min h d, b kb mb gb tb kib mib gib, c f k");
        };
        if a.1 != b.1 {
            return Err("those units measure different things");
        }
        value * a.2 / b.2
    };
    if !out.is_finite() {
        return Err("the result is out of range");
    }
    let mut text = format!("{out:.6}");
    if text.contains('.') {
        text = text.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    Ok(format!("{value} {f} = {text} {t}"))
}

#[cfg(test)]
mod tests {
    use super::{calc, format_instant, parse_rfc3339, regex_test, text_stats, unit_convert};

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

    #[test]
    fn text_is_counted_and_units_convert() {
        assert_eq!(text_stats(""), "characters 0, words 0, lines 0, bytes 0");
        assert_eq!(
            text_stats("ciao a\ntutti"),
            "characters 12, words 3, lines 2, bytes 12"
        );
        assert_eq!(text_stats("è"), "characters 1, words 1, lines 1, bytes 2");
        assert_eq!(unit_convert(1.0, "km", "m").unwrap(), "1 km = 1000 m");
        assert_eq!(unit_convert(1.0, "MI", "km").unwrap(), "1 mi = 1.609344 km");
        assert_eq!(unit_convert(100.0, "c", "f").unwrap(), "100 c = 212 f");
        assert_eq!(unit_convert(0.0, "k", "c").unwrap(), "0 k = -273.15 c");
        assert_eq!(
            unit_convert(1.0, "gib", "mb").unwrap(),
            "1 gib = 1073.741824 mb"
        );
        assert!(unit_convert(1.0, "kg", "m").is_err());
        assert!(unit_convert(1.0, "c", "kg").is_err());
        assert!(unit_convert(1.0, "parsec", "m").is_err());
        assert!(unit_convert(f64::NAN, "m", "km").is_err());
        assert!(unit_convert(f64::MAX, "tb", "b").is_err());
    }

    #[test]
    fn regex_matches_and_hostile_patterns_are_contained() {
        assert_eq!(
            regex_test(r"\d+", "a1 b22 c333").unwrap(),
            "3 matches: \"1\", \"22\", \"333\""
        );
        assert_eq!(regex_test("zz", "abc").unwrap(), "0 matches");
        assert!(regex_test("(", "x").is_err());
        assert!(regex_test("", "x").is_err());
        assert!(regex_test(&"a".repeat(501), "x").is_err());
        // Look-around and backreferences are not supported, so they are refused, not run.
        assert!(regex_test(r"(a)\1", "aa").is_err());
        // The classic catastrophic pattern finishes at once: matching is linear.
        let t = "a".repeat(50_000);
        assert_eq!(
            regex_test("(a+)+$", &t)
                .unwrap()
                .chars()
                .take(9)
                .collect::<String>(),
            "1 matches"
        );
        // A huge repetition is rejected by the size limit.
        assert!(regex_test(r"(\w{100}){100}{100}", "x").is_err());
        let many = regex_test("a", &"a".repeat(30)).unwrap();
        assert!(many.starts_with("30 matches:") && many.ends_with(", ..."));
    }

    #[test]
    fn rfc3339_times_parse_exactly_or_not_at_all() {
        assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_rfc3339("2026-12-12T10:00:00+01:00"),
            parse_rfc3339("2026-12-12T09:00Z")
        );
        assert_eq!(parse_rfc3339("2000-02-29T00:00:00Z"), Some(951_782_400_000));
        for bad in [
            "",
            "domani",
            "2026-13-01T00:00:00Z",
            "2026-02-30T00:00:00Z",
            "2026-12-12 10:00:00Z",
            "2026-12-12T25:00:00Z",
            "2026-12-12T10:00:00",
            "2026-12-12T10:00:00+0100",
        ] {
            assert_eq!(parse_rfc3339(bad), None, "{bad}");
        }
    }
}
