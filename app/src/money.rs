//! Money as decimal strings, end to end (CLAUDE.md): the server sends amounts such as
//! `"-83.1200"`; this module formats them for display and speech without ever turning them
//! into a binary float.

/// A validated decimal amount, kept as its sign, integer digits and fraction digits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Amount {
    negative: bool,
    int: String,
    frac: String,
}

impl Amount {
    /// Parse a decimal string as the API sends it (`-83.1200`, `3100`, `+0.5`).
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        let (negative, rest) = match s.as_bytes().first()? {
            b'-' => (true, &s[1..]),
            b'+' => (false, &s[1..]),
            _ => (false, s),
        };
        let (int, frac) = rest.split_once('.').unwrap_or((rest, ""));
        if int.is_empty() && frac.is_empty() {
            return None;
        }
        if !int.bytes().all(|b| b.is_ascii_digit()) || !frac.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let int = int.trim_start_matches('0');
        let int = if int.is_empty() { "0" } else { int };
        let mut a = Amount {
            negative,
            int: int.to_string(),
            frac: frac.to_string(),
        };
        if a.is_zero() {
            a.negative = false;
        }
        Some(a)
    }

    fn is_zero(&self) -> bool {
        self.int == "0" && self.frac.bytes().all(|b| b == b'0')
    }

    pub fn is_negative(&self) -> bool {
        self.negative
    }

    /// Above zero.
    pub fn is_positive(&self) -> bool {
        !self.negative && !self.is_zero()
    }

    /// The same size, without its sign.
    pub fn abs(&self) -> Amount {
        Amount {
            negative: false,
            ..self.clone()
        }
    }

    /// The same size, the other sign (zero stays zero).
    pub fn negated(&self) -> Amount {
        Amount {
            negative: !self.negative && !self.is_zero(),
            ..self.clone()
        }
    }

    /// Rounded to cents, half away from zero, as (integer digits, two fraction digits).
    fn cents(&self) -> (String, String) {
        let mut digits: Vec<u8> = self.int.bytes().map(|b| b - b'0').collect();
        let mut frac: Vec<u8> = self.frac.bytes().map(|b| b - b'0').collect();
        frac.resize(frac.len().max(3), 0);
        let round_up = frac[2] >= 5;
        digits.extend_from_slice(&frac[..2]);
        if round_up {
            let mut i = digits.len();
            loop {
                if i == 0 {
                    digits.insert(0, 1);
                    break;
                }
                i -= 1;
                if digits[i] == 9 {
                    digits[i] = 0;
                } else {
                    digits[i] += 1;
                    break;
                }
            }
        }
        let split = digits.len() - 2;
        let to_s = |d: &[u8]| d.iter().map(|x| char::from(b'0' + x)).collect::<String>();
        (to_s(&digits[..split]), to_s(&digits[split..]))
    }

    /// The decimal string again (`-83.12`), as the API takes it.
    pub fn decimal(&self) -> String {
        let sign = if self.negative { "-" } else { "" };
        if self.frac.is_empty() {
            format!("{sign}{}", self.int)
        } else {
            format!("{sign}{}.{}", self.int, self.frac)
        }
    }

    /// `-$1,234.57` style display (US formatting until locale work lands).
    pub fn display(&self) -> String {
        let (int, frac) = self.cents();
        let zero = int.bytes().all(|b| b == b'0') && frac == "00";
        let sign = if self.negative && !zero { "-" } else { "" };
        format!("{sign}${}.{frac}", group_thousands(&int))
    }

    /// `-$1,235` style: rounded to whole units, half away from zero (only the first dropped
    /// digit decides, as for cents).
    fn display_whole(&self) -> String {
        let mut digits: Vec<u8> = self.int.bytes().map(|b| b - b'0').collect();
        if self.frac.as_bytes().first().is_some_and(|d| *d >= b'5') {
            let mut i = digits.len();
            loop {
                if i == 0 {
                    digits.insert(0, 1);
                    break;
                }
                i -= 1;
                if digits[i] == 9 {
                    digits[i] = 0;
                } else {
                    digits[i] += 1;
                    break;
                }
            }
        }
        let int: String = digits.iter().map(|d| char::from(b'0' + d)).collect();
        let zero = int.bytes().all(|b| b == b'0');
        let sign = if self.negative && !zero { "-" } else { "" };
        format!("{sign}${}", group_thousands(&int))
    }

    /// The words a screen reader should hear for the amount's direction.
    pub fn spoken(&self) -> String {
        spoken(self.display())
    }

    /// Display in an account's currency, as the web's `formatMoney` does: `-€50.00`,
    /// `£12.00`, `CA$3.10`; a currency without a symbol of its own is its code, `CHF 9.50`.
    pub fn display_in(&self, currency: &str) -> String {
        let code = currency.trim().to_uppercase();
        let symbol = match code.as_str() {
            "" | "USD" => return self.display(),
            "EUR" => "€".to_string(),
            "GBP" => "£".into(),
            "JPY" => "¥".into(),
            "INR" => "₹".into(),
            "CAD" => "CA$".into(),
            "AUD" => "A$".into(),
            "NZD" => "NZ$".into(),
            "MXN" => "MX$".into(),
            _ => format!("{code}\u{a0}"),
        };
        // A currency without minor units (the web reads them from `Intl`) shows whole units.
        let shown = if ZERO_DECIMAL.contains(&code.as_str()) {
            self.display_whole()
        } else {
            self.display()
        };
        match shown.strip_prefix("-$") {
            Some(rest) => format!("-{symbol}{rest}"),
            None => format!("{symbol}{}", &shown[1..]),
        }
    }

    /// [`Amount::display_in`] as a screen reader should hear it.
    pub fn spoken_in(&self, currency: &str) -> String {
        spoken(self.display_in(currency))
    }
}

/// Currencies with no minor units, shown in whole units as the web shows them.
const ZERO_DECIMAL: [&str; 5] = ["JPY", "KRW", "VND", "CLP", "ISK"];

pub fn spoken(shown: String) -> String {
    match shown.strip_prefix('-') {
        Some(rest) => format!("minus {rest}"),
        None => shown,
    }
}

fn group_thousands(int: &str) -> String {
    let int = int.trim_start_matches('0');
    let int = if int.is_empty() { "0" } else { int };
    let mut out = String::with_capacity(int.len() + int.len() / 3);
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}
