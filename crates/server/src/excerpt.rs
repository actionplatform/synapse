use std::collections::BTreeSet;

const BEFORE: usize = 2;
const AFTER: usize = 6;
const LAST: usize = 5;
const MAX_LINE: usize = 1000;
const GAP: &str = "[...]\n";

const SIGNS: [&str; 17] = [
    "error",
    "failed",
    "failure",
    "fatal",
    "panicked",
    "exception",
    "traceback",
    "assert",
    "undefined reference",
    "cannot find",
    "not found",
    "no such file",
    "permission denied",
    "segmentation fault",
    "out of memory",
    "not ok ",
    "timed out",
];
const HARMLESS: [&str; 7] = ["0 error", "no error", "0 failed", "0 failure", "error: 0", "errors: 0", "failed: 0"];

/// Whether a line tells about an error. `10 failed` does, and `0 failed` does not.
fn sign(line: &str) -> bool {
    let mut line = line.to_lowercase();

    for harmless in HARMLESS {
        let start = line.match_indices(harmless).map(|(start, _)| start).find(|start| {
            let digit = |byte: &u8| byte.is_ascii_digit();

            !harmless.starts_with('0') || !start.checked_sub(1).and_then(|before| line.as_bytes().get(before)).is_some_and(digit)
        });

        if let Some(start) = start {
            line.replace_range(start..start + harmless.len(), "");
        }
    }

    SIGNS.iter().any(|sign| line.contains(sign))
}

fn cut(line: &str) -> String {
    let end = line.char_indices().map(|(at, _)| at).find(|at| *at >= MAX_LINE).unwrap_or(line.len());

    format!("{}\n", &line[..end])
}

/// The lines around errors and the last lines of a log, in at most about `size` bytes. The first errors come before the
/// later ones, because they are often the cause.
pub fn excerpt(data: &[u8], size: usize) -> String {
    let text = String::from_utf8_lossy(data);
    let lines: Vec<&str> = text.lines().collect();
    let mut chosen: BTreeSet<usize> = BTreeSet::new();
    let mut used = 0;

    let mut choose = |numbers: &mut dyn Iterator<Item = usize>| {
        for number in numbers {
            let length = lines[number].len().min(MAX_LINE) + 1;

            if chosen.contains(&number) {
                continue;
            }

            if used + length > size {
                return false;
            }

            used += length;
            chosen.insert(number);
        }

        true
    };

    choose(&mut (lines.len().saturating_sub(LAST)..lines.len()).rev());

    for number in (0..lines.len()).filter(|number| sign(lines[*number])) {
        if !choose(&mut (number.saturating_sub(BEFORE)..(number + AFTER + 1).min(lines.len()))) {
            break;
        }
    }

    let mut result = String::new();
    let mut next = 0;

    for number in chosen {
        if number > next {
            result.push_str(GAP);
        }

        result.push_str(&cut(lines[number]));
        next = number + 1;
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_come_with_what_surrounds_them_and_the_end() {
        let mut lines: Vec<String> = (0..1000).map(|number| format!("compiling {number}")).collect();

        lines[500] = "error[E0432]: unresolved import".into();
        lines[501] = "  --> src/lib.rs:7".into();
        lines[999] = "1 passed, 1 failed".into();

        let text = excerpt(lines.join("\n").as_bytes(), 8 << 10);

        assert!(text.starts_with("[...]\ncompiling 498\ncompiling 499\nerror[E0432]: unresolved import\n  --> src/lib.rs:7\n"));
        assert!(text.contains("[...]\ncompiling 995\n") && text.ends_with("1 passed, 1 failed\n"), "{text}");
        assert!(text.len() < 400);
    }

    #[test]
    fn a_small_excerpt_keeps_the_first_error_and_the_end() {
        let lines: Vec<String> = (0..1000).map(|number| format!("error {number:03}")).collect();
        let text = excerpt(lines.join("\n").as_bytes(), 200);

        assert!(text.starts_with("error 000\n") && text.ends_with("error 999\n"), "{text}");
        assert!(text.len() < 220);
    }

    #[test]
    fn a_clean_log_gives_its_last_lines() {
        let text = excerpt("a\nb\nc\nd\ne\nf\n0 failed, 0 errors\n".as_bytes(), 100);

        assert_eq!(text, "[...]\nc\nd\ne\nf\n0 failed, 0 errors\n");
        assert_eq!(excerpt(b"", 100), "");
    }

    #[test]
    fn counts_of_zero_are_not_errors() {
        assert!(sign("test result: FAILED. 3 passed; 10 failed"));
        assert!(sign("0 errors, 2 failed"));
        assert!(!sign("test result: ok. 3 passed; 0 failed; 0 ignored"));
        assert!(!sign("Found 0 errors. Failed: 0"));
    }

    #[test]
    fn a_long_line_is_cut_between_letters() {
        let line = format!("error {}", "é".repeat(5000));
        let text = excerpt(line.as_bytes(), 64 << 10);

        assert!(text.len() < MAX_LINE + 10, "{}", text.len());
    }
}
