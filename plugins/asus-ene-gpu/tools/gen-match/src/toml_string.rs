use std::fmt::Write as _;

/// Encode a single-line TOML basic string for the generated manifest.
pub fn toml_str(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x00'..='\x1f' | '\x7f' => write!(out, "\\u{:04X}", c as u32).unwrap(),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

#[test]
fn escapes_toml_basic_string_characters() {
    assert_eq!(
        toml_str("GPU \"OC\"\\\0\n\x7f™"),
        r#""GPU \"OC\"\\\u0000\u000A\u007F™""#
    );
}
