// Copyright 2026 Roy Woods
//! Python-compatible rounding (banker's round, half to even) used by the
//! backtest equity curve (`round(x, 2)`). Rounding is performed on the exact
//! decimal expansion of the binary float so halfway cases match CPython.

pub fn python_round(x: f64, ndigits: i32) -> f64 {
    if !x.is_finite() {
        return x;
    }
    let negative = x.is_sign_negative();
    let abs = x.abs();
    // Exact decimal expansion of an IEEE-754 f64 fits in well under 1100 digits.
    let raw = format!("{abs:.1100}");
    let rounded = round_decimal_str(&raw, ndigits.max(0) as usize);
    let v: f64 = rounded.parse().unwrap_or(abs);
    if negative {
        -v
    } else {
        v
    }
}

fn round_decimal_str(raw: &str, ndigits: usize) -> String {
    let (int_part, frac_part) = match raw.split_once('.') {
        Some((a, b)) => (a.to_string(), b.to_string()),
        None => (raw.to_string(), String::new()),
    };
    let mut frac = frac_part.into_bytes();
    if frac.len() < ndigits {
        frac.resize(ndigits, b'0');
    }
    if ndigits == 0 {
        let first = frac.first().copied().unwrap_or(b'0');
        let rest_nonzero = frac.iter().skip(1).any(|c| *c != b'0');
        let mut digits: Vec<u8> = int_part.bytes().collect();
        if first > b'5'
            || (first == b'5' && rest_nonzero)
            || (first == b'5' && !rest_nonzero && last_digit_odd(&digits))
        {
            increment(&mut digits);
        }
        return String::from_utf8(digits).unwrap();
    }
    let keep = ndigits;
    let next = frac.get(keep).copied().unwrap_or(b'0');
    let rest_nonzero = frac.iter().skip(keep + 1).any(|c| *c != b'0');
    let mut kept: Vec<u8> = frac[..keep].to_vec();
    let last_odd = kept.last().map(|c| (c - b'0') % 2 == 1).unwrap_or_else(|| {
        int_part
            .as_bytes()
            .last()
            .map(|c| (c - b'0') % 2 == 1)
            .unwrap_or(false)
    });
    let round_up = next > b'5'
        || (next == b'5' && rest_nonzero)
        || (next == b'5' && !rest_nonzero && last_odd);
    if round_up && increment(&mut kept) {
        kept = vec![b'0'; keep];
        let mut ints: Vec<u8> = int_part.bytes().collect();
        increment(&mut ints);
        return format!(
            "{}.{}",
            String::from_utf8(ints).unwrap(),
            String::from_utf8(kept).unwrap()
        );
    }
    format!("{int_part}.{}", String::from_utf8(kept).unwrap())
}

fn last_digit_odd(digits: &[u8]) -> bool {
    digits.last().map(|c| (c - b'0') % 2 == 1).unwrap_or(false)
}

/// Increment a decimal digit buffer. Returns true if it overflowed.
fn increment(digits: &mut Vec<u8>) -> bool {
    for d in digits.iter_mut().rev() {
        if *d < b'9' {
            *d += 1;
            return false;
        }
        *d = b'0';
    }
    digits.insert(0, b'1');
    true
}

/// Format like Python `{:.Nf}` for a finite float.
pub fn py_fixed(x: f64, digits: usize) -> String {
    format!("{x:.digits$}")
}
