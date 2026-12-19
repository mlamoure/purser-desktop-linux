use purser_desktop::money::Amount;

fn shown(s: &str) -> String {
    Amount::parse(s).expect(s).display()
}

#[test]
fn formats_server_amounts_to_cents() {
    assert_eq!(shown("-83.1200"), "-$83.12");
    assert_eq!(shown("3100"), "$3,100.00");
    assert_eq!(shown("0.5"), "$0.50");
    assert_eq!(shown("+1234567.891"), "$1,234,567.89");
}

#[test]
fn rounds_half_away_from_zero_on_digits() {
    assert_eq!(shown("0.005"), "$0.01");
    assert_eq!(shown("-0.005"), "-$0.01");
    assert_eq!(shown("9.995"), "$10.00");
    assert_eq!(shown("999.9999"), "$1,000.00");
    assert_eq!(shown("0.0049"), "$0.00");
}

#[test]
fn zero_is_never_negative() {
    assert_eq!(shown("-0.00"), "$0.00");
    assert_eq!(shown("-0.001"), "$0.00");
    assert!(!Amount::parse("-0").unwrap().is_negative());
}

#[test]
fn speaks_the_sign() {
    assert_eq!(Amount::parse("-83.12").unwrap().spoken(), "minus $83.12");
    assert_eq!(Amount::parse("83.12").unwrap().spoken(), "$83.12");
}

#[test]
fn refuses_what_is_not_a_decimal() {
    for bad in ["", "-", ".", "1e5", "12,34", "NaN", "1.2.3", " - 1"] {
        assert!(Amount::parse(bad).is_none(), "{bad:?} parsed");
    }
}
