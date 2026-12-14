//! Sums typed into the search box (Calc.cs): numbers, + − × ÷ ^ (and x for times), brackets, percent, sqrt(),
//! pi and e. A small hand-written parser: nothing typed is ever run as code.

use crate::win::GetLocaleInfoEx;

/// The answer, when `input` is a sum: it has a digit, at least one operator or function, and nothing that isn't
/// maths. "2+2=" and "=2+2" work too.
pub fn evaluate(input: &str) -> Option<f64> {
    let mut s: Vec<char> = input.trim().chars().collect();
    if s.first() == Some(&'=') { s.remove(0); }
    if s.last() == Some(&'=') { s.pop(); }
    if s.is_empty() || s.iter().map(|c| c.len_utf16()).sum::<usize>() > 200 { return None; }
    if !s.iter().any(|c| c.is_ascii_digit()) { return None; }
    let mut p = Parser { s, i: 0, depth: 0, did_work: false };
    let (v, _) = p.expression().ok()?;
    p.skip_space();
    if !p.at_end() || !p.did_work || v.is_nan() || v.is_infinite() { return None; }
    Some(round(v))
}

/// For showing: up to 10 significant digits, the user's own thousands separators, no trailing zeros.
pub fn format(v: f64) -> String {
    let v = round(v);
    let a = v.abs();
    let (dec, group) = locale_marks();
    if a != 0.0 && (a >= 1e15 || a < 1e-9) { return g10(v, &dec); }
    let fixed = trim_zeros(&format!("{:.10}", a));
    let (int, frac) = match fixed.split_once('.') { Some((i, f)) => (i.to_string(), Some(f.to_string())), None => (fixed.clone(), None) };
    let mut grouped = String::new();
    let digits: Vec<char> = int.chars().collect();
    for (k, c) in digits.iter().enumerate() {
        if k > 0 && (digits.len() - k) % 3 == 0 { grouped.push_str(&group); }
        grouped.push(*c);
    }
    let mut out = if v < 0.0 { format!("-{grouped}") } else { grouped };
    if let Some(f) = frac { out.push_str(&dec); out.push_str(&f); }
    out
}

/// For the clipboard: the plain number, no separators ("1435.2").
pub fn plain(v: f64) -> String {
    let v = round(v);
    let a = v.abs();
    if a != 0.0 && (a >= 1e15 || a < 1e-9) { return g10(v, "."); }
    let s = trim_zeros(&format!("{:.10}", a));
    if v < 0.0 { format!("-{s}") } else { s }
}

fn trim_zeros(s: &str) -> String {
    if !s.contains('.') { return s.to_string(); }
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// .NET's "G10" in scientific form: "1.234567891E+15".
fn g10(v: f64, dec: &str) -> String {
    let s = format!("{:.9e}", v);
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    let m = trim_zeros(m).replace('.', dec);
    let e: i32 = e.parse().unwrap_or(0);
    format!("{m}E{}{:02}", if e < 0 { '-' } else { '+' }, e.abs())
}

/// To 10 significant digits (no "-0").
fn round(v: f64) -> f64 {
    if v == 0.0 || v.is_nan() || v.is_infinite() { return 0.0; }
    let r: f64 = format!("{:.9e}", v).parse().unwrap_or(v);
    if r == 0.0 { 0.0 } else { r }
}

/// The user's decimal mark and thousands separator (CultureInfo.CurrentCulture's).
fn locale_marks() -> (String, String) {
    use windows::Win32::Globalization::{LOCALE_SDECIMAL, LOCALE_STHOUSAND};
    let get = |what: u32, fallback: &str| -> String {
        let mut buf = [0u16; 8];
        let n = GetLocaleInfoEx(None, what, Some(&mut buf));
        if n > 1 { String::from_utf16_lossy(&buf[..n as usize - 1]) } else { fallback.to_string() }
    };
    (get(LOCALE_SDECIMAL, "."), get(LOCALE_STHOUSAND, ","))
}

struct Bad;

/// expression := term (('+' | '-') term)*
/// term       := unary (('*' | '/') unary)*
/// unary      := ('-' | '+') unary | power
/// power      := postfix ('^' unary)?
/// postfix    := primary '%'?
/// primary    := number | '(' expression ')' | sqrt(…) | √x | pi | e
struct Parser { s: Vec<char>, i: usize, depth: u32, did_work: bool }

impl Parser {
    fn at_end(&self) -> bool { self.i >= self.s.len() }
    fn skip_space(&mut self) { while self.i < self.s.len() && self.s[self.i].is_whitespace() { self.i += 1; } }
    fn peek(&mut self) -> char { self.skip_space(); self.s.get(self.i).copied().unwrap_or('\0') }

    /// The value, and whether it was a bare percentage (so "x + 15%" means x plus 15% of x).
    fn expression(&mut self) -> Result<(f64, bool), Bad> {
        self.depth += 1;
        if self.depth > 64 { return Err(Bad); }
        let (mut v, mut pct) = self.term()?;
        loop {
            let c = self.peek();
            if matches!(c, '+' | '-' | '−') {
                self.i += 1;
                let (r, rp) = self.term()?;
                let add = if rp { v * r } else { r };
                v = if c == '+' { v + add } else { v - add };
                pct = false;
                self.did_work = true;
            } else { break; }
        }
        self.depth -= 1;
        Ok((v, pct))
    }

    fn term(&mut self) -> Result<(f64, bool), Bad> {
        let (mut v, mut pct) = self.unary()?;
        loop {
            let c = self.peek();
            if matches!(c, '*' | '×' | '·' | 'x' | 'X' | '/' | '÷' | ':') {
                self.i += 1;
                let (r, _) = self.unary()?;
                v = if matches!(c, '/' | '÷' | ':') { v / r } else { v * r };
                pct = false;
                self.did_work = true;
            } else { break; }
        }
        Ok((v, pct))
    }

    fn unary(&mut self) -> Result<(f64, bool), Bad> {
        let c = self.peek();
        if c == '-' || c == '−' { self.i += 1; let (v, p) = self.unary()?; return Ok((-v, p)); }
        if c == '+' { self.i += 1; return self.unary(); }
        self.power()
    }

    fn power(&mut self) -> Result<(f64, bool), Bad> {
        let (v, pct) = self.postfix()?;
        if self.peek() == '^' {
            self.i += 1;
            let (r, _) = self.unary()?; // right to left: 2^3^2 = 2^9
            self.did_work = true;
            return Ok((v.powf(r), false));
        }
        Ok((v, pct))
    }

    fn postfix(&mut self) -> Result<(f64, bool), Bad> {
        let v = self.primary()?;
        if self.peek() == '%' {
            self.i += 1;
            self.did_work = true;
            return Ok((v / 100.0, true));
        }
        Ok((v, false))
    }

    fn primary(&mut self) -> Result<f64, Bad> {
        let c = self.peek();
        if c == '(' {
            self.i += 1;
            let (v, _) = self.expression()?;
            if self.peek() != ')' { return Err(Bad); }
            self.i += 1;
            return Ok(v);
        }
        if c == '√' {
            self.i += 1;
            self.did_work = true;
            return Ok(self.postfix()?.0.sqrt());
        }
        if c.is_ascii_digit() || c == '.' || c == ',' { return self.number(); }
        if c == 'π' { self.i += 1; self.did_work = true; return Ok(std::f64::consts::PI); }
        if c.is_ascii_alphabetic() {
            let start = self.i;
            while self.i < self.s.len() && self.s[self.i].is_ascii_alphabetic() { self.i += 1; }
            let word: String = self.s[start..self.i].iter().collect::<String>().to_ascii_lowercase();
            match word.as_str() {
                "pi" => { self.did_work = true; return Ok(std::f64::consts::PI); }
                "e" => { self.did_work = true; return Ok(std::f64::consts::E); }
                "sqrt" => {
                    if self.peek() != '(' { return Err(Bad); }
                    self.i += 1;
                    let (v, _) = self.expression()?;
                    if self.peek() != ')' { return Err(Bad); }
                    self.i += 1;
                    self.did_work = true;
                    return Ok(v.sqrt());
                }
                _ => {}
            }
        }
        Err(Bad)
    }

    /// A number, with "." or "," as the decimal mark. When both appear, the last one is the decimal mark and the
    /// other separates thousands ("1,234.5", "1.234,5"). A lone "," followed by exactly three digits separates
    /// thousands where the user's own language writes numbers that way ("1,500"); otherwise it is the decimal
    /// mark ("1,5").
    fn number(&mut self) -> Result<f64, Bad> {
        let start = self.i;
        while self.i < self.s.len() {
            let ch = self.s[self.i];
            if ch.is_ascii_digit() { self.i += 1; continue; }
            // A separator only belongs to the number when a digit follows it ("2, 3" is not a number).
            if (ch == '.' || ch == ',') && self.i + 1 < self.s.len() && self.s[self.i + 1].is_ascii_digit() { self.i += 1; continue; }
            break;
        }
        let raw: Vec<char> = self.s[start..self.i].to_vec();
        if raw.is_empty() { return Err(Bad); }
        let count = |c: char| raw.iter().filter(|&&x| x == c).count();
        let last = |c: char| raw.iter().rposition(|&x| x == c);
        let (dots, commas) = (count('.'), count(','));
        let mut dec: Option<char> = None;
        if dots > 0 && commas > 0 {
            let d = if last('.') > last(',') { '.' } else { ',' };
            if count(d) > 1 { return Err(Bad); }
            dec = Some(d);
        } else if dots == 1 {
            dec = Some('.');
        } else if commas == 1 {
            let after = raw.len() - raw.iter().position(|&x| x == ',').unwrap_or(0) - 1;
            let thousands = locale_marks().0 != "," && after == 3;
            dec = if thousands { None } else { Some(',') };
        }
        // Several of the same mark ("1,234,567" or "1.234.567"): those separate thousands.
        let mut sb = String::with_capacity(raw.len());
        for &ch in &raw {
            if ch.is_ascii_digit() { sb.push(ch); } else if Some(ch) == dec { sb.push('.'); }
        }
        // .NET's AllowDecimalPoint takes "5." and ".5".
        if sb == "." { return Err(Bad); }
        sb.parse::<f64>().map_err(|_| Bad)
    }
}
