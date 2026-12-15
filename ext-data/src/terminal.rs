//! Text printed by the command-line programs.
//!
//! Names, notes and messages may come from files made by someone else (the
//! header of an S-record, an OBD-II reading in JSON). Written as they are,
//! control characters in them could move the cursor, erase or recolour what is
//! on the screen, or change the direction of the text, and so show something
//! that the program did not say.
//!
//! They are written as `\u001b`: visible, and also a valid escape inside a
//! JSON string, so JSON output keeps its meaning.

/// Whether a terminal may act on `c` instead of showing it: C0, DEL and C1
/// controls, and the characters that change the direction of the text.
fn is_unsafe(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

fn escape(text: &str, keep: impl Fn(char) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if is_unsafe(c) && !keep(c) {
            out.push_str(&format!("\\u{:04x}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

/// `text` safe to print; line breaks and tabs are kept.
#[must_use]
pub fn printable(text: &str) -> String {
    escape(text, |c| matches!(c, '\n' | '\t'))
}

/// `text` safe to print as part of one line: line breaks and tabs are escaped
/// too, so text from a file cannot pass for other lines of the output.
#[must_use]
pub fn single_line(text: &str) -> String {
    escape(text, |_| false)
}

/// `println!` whose text goes through [`printable`](crate::terminal::printable).
#[macro_export]
macro_rules! safe_println {
    ($($arg:tt)*) => {
        ::std::println!("{}", $crate::terminal::printable(&::std::format!($($arg)*)))
    };
}

/// `eprintln!` whose text goes through [`printable`](crate::terminal::printable).
#[macro_export]
macro_rules! safe_eprintln {
    ($($arg:tt)*) => {
        ::std::eprintln!("{}", $crate::terminal::printable(&::std::format!($($arg)*)))
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_text_is_unchanged() {
        let text = "Concessionária — 80.000 km\n\t“ação” ½ 漢字 🚗";
        assert_eq!(printable(text), text);
    }

    #[test]
    fn controls_and_direction_marks_are_escaped() {
        assert_eq!(
            printable("a\u{1b}[2J\r\u{7f}\u{9b}\u{202e}b\n"),
            "a\\u001b[2J\\u000d\\u007f\\u009b\\u202eb\n"
        );
        assert_eq!(single_line("a\n\tb"), "a\\u000a\\u0009b");
    }
}
