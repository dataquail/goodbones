//! What every renderer shares (`packages/cli/src/output.ts` and `report.ts`), with JavaScript's
//! arithmetic: a string's length is in UTF-16 code units, and a fraction prints floored.

use goodbones_core::kernel::violation::Violation;
use goodbones_core::modules::policy::domain::report::ReportedViolation;

/// `count(n, noun, plural)`.
pub(crate) fn count(n: usize, noun: &str, plural: &str) -> String {
    format!("{n} {}", if n == 1 { noun } else { plural })
}

/// `count(n, noun)`, with the plural `noun + "s"`.
pub(crate) fn count_s(n: usize, noun: &str) -> String {
    count(n, noun, &format!("{noun}s"))
}

fn width(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `text.padStart(target)`.
pub(crate) fn pad_start(text: &str, target: usize) -> String {
    format!("{}{text}", " ".repeat(target.saturating_sub(width(text))))
}

/// `text.padEnd(target)`.
pub(crate) fn pad_end(text: &str, target: usize) -> String {
    format!("{text}{}", " ".repeat(target.saturating_sub(width(text))))
}

/// `${Math.floor(fraction * 100)}%`.
pub(crate) fn percent(fraction: f64) -> String {
    let floored = (fraction * 100.0).floor();
    format!("{}%", goodbones_core::kernel::value::js_number(floored))
}

/// A number as `String(n)` prints it.
pub(crate) fn number(value: f64) -> String {
    goodbones_core::kernel::value::js_number(value)
}

/// `describe(violation)`: the file, and the rule's message under it.
pub(crate) fn describe(one: &ReportedViolation) -> String {
    let violation = Violation {
        kind: one.kind,
        rule_name: one.rule_name.clone(),
        message: one.message.clone(),
        file: one.file.clone(),
        subject: one.subject.clone(),
    };
    format!("  {}\n      {}", one.file, violation.formatted_message())
}

/// The unreached ceiling beside a coverage row, and the ratchet's nudge under it.
pub(crate) fn unreached_mark(covered: usize, total: usize, ceiling: Option<f64>) -> String {
    let Some(ceiling) = ceiling else {
        return String::new();
    };
    let left = total.saturating_sub(covered);
    #[expect(
        clippy::cast_precision_loss,
        reason = "`unreached` is a file count, compared with its ceiling as the TypeScript CLI compares numbers; no repository has 2^53 files"
    )]
    let left_number = left as f64;
    if left_number > ceiling {
        return format!("  {left} unreached > {} ✗", number(ceiling));
    }
    format!(
        "  {left} unreached ≤ {} ✓{}",
        number(ceiling),
        if left_number < ceiling {
            format!(", lower it to {left}")
        } else {
            String::new()
        }
    )
}

/// `outsideNote(outside)`.
pub(crate) fn outside_note(outside: usize) -> String {
    if outside == 0 {
        String::new()
    } else {
        format!(", {} outside the limits", count_s(outside, "file"))
    }
}

/// The coverage row's floor mark.
pub(crate) fn floor_mark(fraction: f64, floor: Option<f64>) -> String {
    match floor {
        None => String::new(),
        Some(floor) if fraction >= floor => format!("  ≥ {} ✓", percent(floor)),
        Some(floor) => format!("  < {} ✗", percent(floor)),
    }
}

#[cfg(test)]
mod tests {
    use super::{count_s, pad_end, pad_start, percent, unreached_mark};

    #[test]
    fn it_counts_pads_and_floors_as_javascript_does() {
        assert_eq!(count_s(1, "file"), "1 file");
        assert_eq!(count_s(2, "file"), "2 files");
        assert_eq!(pad_start("7", 3), "  7");
        assert_eq!(pad_end("é", 3), "é  ");
        assert_eq!(pad_end("\u{1F600}", 3), "\u{1F600} ");
        assert_eq!(percent(0.999), "99%");
        assert_eq!(percent(1.0), "100%");
        assert_eq!(percent(0.0), "0%");
        assert_eq!(unreached_mark(3, 5, Some(2.0)), "  2 unreached ≤ 2 ✓");
        assert_eq!(
            unreached_mark(3, 5, Some(4.0)),
            "  2 unreached ≤ 4 ✓, lower it to 2"
        );
        assert_eq!(unreached_mark(1, 5, Some(2.0)), "  4 unreached > 2 ✗");
    }
}
