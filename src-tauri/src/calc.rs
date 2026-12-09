/// Arithmetic for the launcher search box: + - * / ^, parentheses,
/// unary minus, decimals. Anything unrecognized fails the whole parse.
pub fn evaluate(expr: &str) -> Option<String> {
    let mut parser = Parser {
        chars: expr.chars().peekable(),
    };
    let value = parser.parse_expr()?;
    parser.skip_ws();
    if parser.chars.next().is_some() {
        return None; // trailing garbage (e.g. "12abc")
    }
    if !value.is_finite() {
        return None; // division by zero, overflow
    }
    Some(format_result(value))
}

struct Parser<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
}

impl<'a> Parser<'a> {
    fn skip_ws(&mut self) {
        while matches!(self.chars.peek(), Some(c) if c.is_whitespace()) {
            self.chars.next();
        }
    }

    fn parse_expr(&mut self) -> Option<f64> {
        let mut value = self.parse_term()?;
        loop {
            self.skip_ws();
            match self.chars.peek() {
                Some('+') => {
                    self.chars.next();
                    value += self.parse_term()?;
                }
                Some('-') => {
                    self.chars.next();
                    value -= self.parse_term()?;
                }
                _ => return Some(value),
            }
        }
    }

    fn parse_term(&mut self) -> Option<f64> {
        let mut value = self.parse_unary()?;
        loop {
            self.skip_ws();
            match self.chars.peek() {
                Some('*') => {
                    self.chars.next();
                    value *= self.parse_unary()?;
                }
                Some('/') => {
                    self.chars.next();
                    value /= self.parse_unary()?;
                }
                _ => return Some(value),
            }
        }
    }

    fn parse_unary(&mut self) -> Option<f64> {
        self.skip_ws();
        match self.chars.peek() {
            Some('-') => {
                self.chars.next();
                Some(-self.parse_unary()?)
            }
            Some('+') => {
                self.chars.next();
                self.parse_unary()
            }
            _ => self.parse_power(),
        }
    }

    // Right-associative (2^3^2 = 512) and the exponent may be unary (2^-1)
    fn parse_power(&mut self) -> Option<f64> {
        let base = self.parse_primary()?;
        self.skip_ws();
        if self.chars.peek() == Some(&'^') {
            self.chars.next();
            let exponent = self.parse_unary()?;
            return Some(base.powf(exponent));
        }
        Some(base)
    }

    fn parse_primary(&mut self) -> Option<f64> {
        self.skip_ws();
        match self.chars.peek()? {
            '(' => {
                self.chars.next();
                let value = self.parse_expr()?;
                self.skip_ws();
                if self.chars.next()? != ')' {
                    return None;
                }
                Some(value)
            }
            c if c.is_ascii_digit() || *c == '.' => self.parse_number(),
            _ => None,
        }
    }

    fn parse_number(&mut self) -> Option<f64> {
        let mut text = String::new();
        let mut dots = 0;
        while let Some(&c) = self.chars.peek() {
            if c.is_ascii_digit() {
                text.push(c);
                self.chars.next();
            } else if c == '.' {
                dots += 1;
                if dots > 1 {
                    break;
                }
                text.push(c);
                self.chars.next();
            } else {
                break;
            }
        }
        text.parse::<f64>().ok()
    }
}

// 10 decimals then trim: hides float noise (0.1+0.2 → "0.3") without
// flattening 1/3 or 1e-9.
fn format_result(value: f64) -> String {
    let text = format!("{:.10}", value);
    let text = text.trim_end_matches('0');
    text.trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::evaluate;

    #[test]
    fn evaluates_with_precedence_and_parentheses() {
        assert_eq!(evaluate("2+3*4").as_deref(), Some("14"));
        assert_eq!(evaluate("(2+3)*4").as_deref(), Some("20"));
        assert_eq!(evaluate("10 / 4").as_deref(), Some("2.5"));
        assert_eq!(evaluate("2*-3").as_deref(), Some("-6"));
    }

    #[test]
    fn power_is_right_associative_and_takes_unary_exponents() {
        assert_eq!(evaluate("2^3^2").as_deref(), Some("512"));
        assert_eq!(evaluate("-2^2").as_deref(), Some("-4"));
        assert_eq!(evaluate("2^-1").as_deref(), Some("0.5"));
    }

    #[test]
    fn formats_decimals_without_float_noise() {
        assert_eq!(evaluate("0.1+0.2").as_deref(), Some("0.3"));
        assert_eq!(evaluate("1000*1000").as_deref(), Some("1000000"));
        assert_eq!(evaluate("1/3").as_deref(), Some("0.3333333333"));
    }

    #[test]
    fn rejects_incomplete_invalid_and_divergent_input() {
        assert_eq!(evaluate("2 +"), None);
        assert_eq!(evaluate("abc"), None);
        assert_eq!(evaluate("12abc"), None);
        assert_eq!(evaluate("1/0"), None);
        assert_eq!(evaluate("(2+3"), None);
        assert_eq!(evaluate(""), None);
    }
}
