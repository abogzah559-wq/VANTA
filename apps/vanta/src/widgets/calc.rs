//! The search box's calculator: what is typed is worked out when it is
//! sums and nothing else — `12*(3+4)`, `2^10`, `15% of 240`, `sqrt(2)`.
//! Anything that isn't a sum gives `None`, and the box searches instead.

/// How deep brackets may go: enough for any sum a person types.
const DEEPEST: u32 = 32;

struct Reader<'a> {
    text: &'a [u8],
    at: usize,
    depth: u32,
}

impl Reader<'_> {
    fn space(&mut self) {
        while self.text.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }

    fn take(&mut self, c: u8) -> bool {
        self.space();
        if self.text.get(self.at) == Some(&c) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn word(&mut self, w: &str) -> bool {
        self.space();
        let end = self.at + w.len();
        let fits = self
            .text
            .get(self.at..end)
            .is_some_and(|t| t.eq_ignore_ascii_case(w.as_bytes()))
            && !self.text.get(end).is_some_and(u8::is_ascii_alphabetic);
        if fits {
            self.at = end;
        }
        fits
    }

    /// Sums and differences.
    fn sum(&mut self) -> Option<f64> {
        let mut value = self.product()?;
        loop {
            if self.take(b'+') {
                value += self.product()?;
            } else if self.take(b'-') {
                value -= self.product()?;
            } else {
                return Some(value);
            }
        }
    }

    fn product(&mut self) -> Option<f64> {
        let mut value = self.power()?;
        loop {
            if self.take(b'*') || self.take(b'x') {
                value *= self.power()?;
            } else if self.take(b'/') {
                value /= self.power()?;
            } else if self.word("mod") {
                value %= self.power()?;
            } else if self.word("of") {
                // "15% of 240": the percentage is already a fraction.
                value *= self.power()?;
            } else {
                return Some(value);
            }
        }
    }

    fn power(&mut self) -> Option<f64> {
        let base = self.signed()?;
        if self.take(b'^') {
            // Right to left: 2^3^2 is 2^9.
            let to = self.power()?;
            return Some(base.powf(to));
        }
        Some(base)
    }

    fn signed(&mut self) -> Option<f64> {
        if self.take(b'-') {
            return self.signed().map(|v| -v);
        }
        if self.take(b'+') {
            return self.signed();
        }
        let mut value = self.atom()?;
        while self.take(b'%') {
            value /= 100.0;
        }
        Some(value)
    }

    fn atom(&mut self) -> Option<f64> {
        self.space();
        if self.take(b'(') {
            self.depth += 1;
            if self.depth > DEEPEST {
                return None;
            }
            let value = self.sum()?;
            self.depth -= 1;
            return self.take(b')').then_some(value);
        }
        for (name, f) in [
            ("sqrt", f64::sqrt as fn(f64) -> f64),
            ("abs", f64::abs),
            ("round", f64::round),
        ] {
            if self.word(name) {
                return self.atom().map(f);
            }
        }
        if self.word("pi") {
            return Some(std::f64::consts::PI);
        }
        let from = self.at;
        while self
            .text
            .get(self.at)
            .is_some_and(|c| c.is_ascii_digit() || *c == b'.' || *c == b',')
        {
            self.at += 1;
        }
        let digits: String = std::str::from_utf8(&self.text[from..self.at])
            .ok()?
            .chars()
            .filter(|c| *c != ',')
            .collect();
        digits.parse().ok()
    }
}

/// What `text` comes to, when it is a sum with something to work out (a
/// bare number is not: it is searched for like any other word).
pub fn work_out(text: &str) -> Option<f64> {
    // Arabic digits and signs are sums too.
    let plain: String = text
        .chars()
        .map(|c| match c {
            '٠'..='٩' => char::from(b'0' + (c as u32 - '٠' as u32) as u8),
            '×' => '*',
            '÷' => '/',
            '−' => '-',
            '٫' => '.',
            '٪' => '%',
            other => other,
        })
        .collect();
    let plain = plain.trim().trim_end_matches('=').trim();
    if plain.len() > 200
        || !plain
            .chars()
            .any(|c| "+-*/^%(x".contains(c) || c.is_alphabetic())
    {
        return None;
    }
    if !plain.chars().any(|c| c.is_ascii_digit()) && !plain.eq_ignore_ascii_case("pi") {
        return None;
    }
    let mut reader = Reader {
        text: plain.as_bytes(),
        at: 0,
        depth: 0,
    };
    let value = reader.sum()?;
    reader.space();
    (reader.at == plain.len() && value.is_finite()).then_some(value)
}

/// A result as it is shown: whole numbers whole, the rest to at most six
/// places with no trailing zeros, thousands apart.
pub fn show(value: f64) -> String {
    // The largest have no places to round, and would go past the end.
    let rounded = if value.abs() < 1e15 {
        (value * 1e6).round() / 1e6
    } else {
        value
    };
    if rounded.abs() >= 1e15 {
        return format!("{rounded:e}");
    }
    let text = format!("{rounded:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    let (whole, rest) = text.split_once('.').map_or((text, ""), |(w, r)| (w, r));
    let (sign, digits) = whole.strip_prefix('-').map_or(("", whole), |d| ("-", d));
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    let sign = if out == "0" && rest.is_empty() {
        ""
    } else {
        sign
    };
    if rest.is_empty() {
        format!("{sign}{out}")
    } else {
        format!("{sign}{out}.{rest}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_are_worked_out_in_the_usual_order() {
        for (text, value) in [
            ("1+2*3", 7.0),
            ("(1+2)*3", 9.0),
            ("2^10", 1024.0),
            ("2^3^2", 512.0),
            ("-3+5", 2.0),
            ("10/4", 2.5),
            ("15% of 240", 36.0),
            ("200 + 10%", 200.1),
            ("sqrt(16)+1", 5.0),
            ("7 mod 4", 3.0),
            ("1,200 * 2", 2400.0),
            ("٣ × ٤", 12.0),
            ("12 / 4 =", 3.0),
            ("3 x 4", 12.0),
        ] {
            let got = work_out(text).unwrap_or(f64::NAN);
            assert!((got - value).abs() < 1e-9, "{text}: {got}");
        }
    }

    #[test]
    fn what_is_not_a_sum_is_left_to_the_search() {
        for text in [
            "",
            "42",
            "chrome",
            "notepad++",
            "c++",
            "1+",
            "(1+2",
            "1/0",
            "x",
            "of",
            "3 apples",
            "2 +* 3",
            "sqrt",
            "--",
            "1 2",
        ] {
            assert_eq!(work_out(text), None, "{text}");
        }
    }

    #[test]
    fn results_read_well() {
        assert_eq!(show(7.0), "7");
        assert_eq!(show(2.5), "2.5");
        assert_eq!(show(1234567.0), "1,234,567");
        assert_eq!(show(-1234.5), "-1,234.5");
        assert_eq!(show(1.0 / 3.0), "0.333333");
        assert_eq!(show(-0.0000001), "0");
        assert_eq!(show(100.0), "100");
        // Too large to be rounded, and a number all the same.
        assert_eq!(show(2f64.powi(1010)), format!("{:e}", 2f64.powi(1010)));
    }

    proptest::proptest! {
        /// Whatever is typed, working it out never panics and never gives
        /// something that can't be shown.
        #[test]
        fn anything_typed_is_safe(text in "[0-9+\\-*/^%(). a-z,]{0,60}") {
            if let Some(v) = work_out(&text) {
                proptest::prop_assert!(v.is_finite());
                let _ = show(v);
            }
        }

        #[test]
        fn deep_brackets_end(n in 0usize..400) {
            let text = format!("{}1{}", "(".repeat(n), ")".repeat(n));
            let _ = work_out(&text);
        }
    }
}
