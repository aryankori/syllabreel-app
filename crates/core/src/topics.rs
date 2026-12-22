//! Finds the topics of a syllabus, in course order.
//!
//! Three layouts are understood: a session table (the usual course outline PDF),
//! unit or module headings with their contents below, and a plain list. The
//! result is meant to be checked by a person before any search runs.

use crate::{
    Error, Result, Syllabus, Topic,
    text::{terms, words},
};

pub fn parse(raw: &str) -> Result<Syllabus> {
    let text = clean(raw);
    let lines: Vec<&str> = text.lines().collect();
    let rows = table_rows(&lines)
        .or_else(|| unit_rows(&lines))
        .unwrap_or_else(|| list_rows(&lines));
    let topics = merge_repeats(rows);
    if topics.is_empty() {
        return Err(Error::NoTopics);
    }
    Ok(Syllabus {
        course: course_name(&lines),
        topics,
    })
}

/// One syllabus entry before it is split into title and subtopics.
#[derive(Debug, Default)]
struct Row {
    label: String,
    text: String,
    /// Entries that were listed below this one.
    children: Vec<String>,
}

/// Zero-width characters become spaces, not nothing: Google Docs puts one between
/// "14." and "3D", and removing it would read as item 14.3.
fn clean(raw: &str) -> String {
    raw.chars()
        .map(|c| match c {
            '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}' | '\u{a0}' | '\t' => ' ',
            '\r' => ' ',
            '\u{2013}' | '\u{2014}' | '\u{2212}' => '-',
            '\u{2018}' | '\u{2019}' => '\'',
            c => c,
        })
        .collect::<String>()
        // A page break gets a line of its own, so that it can end a table row.
        .replace('\u{c}', "\n\u{c}\n")
}

fn course_name(lines: &[&str]) -> String {
    for line in lines {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim().to_lowercase();
        if [
            "course name",
            "course title",
            "name of the course",
            "subject",
            "course",
        ]
        .contains(&key.as_str())
            && !value.trim().is_empty()
        {
            let value = squeeze(value);
            // "ECO101 - Microeconomics": drop the code in front.
            if let Some((code, name)) = value.split_once(" - ")
                && code.len() <= 10
                && !code.contains(' ')
            {
                return name.trim().to_string();
            }
            return value;
        }
    }
    // Otherwise a first line such as "Thermodynamics Topics (July)".
    let first = lines
        .iter()
        .map(|l| squeeze(l))
        .find(|l| !l.is_empty())
        .unwrap_or_default();
    let lower = first.to_lowercase();
    for marker in ["course outline", "syllabus", "topics"] {
        if let Some(at) = lower.find(marker) {
            // Lowercasing can change byte lengths, so only cut plain ASCII lines.
            if first.is_ascii() {
                return first[..at]
                    .trim_matches(|c: char| !c.is_alphanumeric())
                    .to_string();
            }
        }
    }
    String::new()
}

// ---------------------------------------------------------------- session table

const TABLE_ENDS: &[&str] = &[
    "reference",
    "textbook",
    "text book",
    "bibliography",
    "suggested reading",
    "evaluation",
    "assessment",
    "field exercise",
];

/// A short line of its own, such as "Evaluation" or "Suggested Reading and materials",
/// that says the topics are over.
fn is_end_heading(line: &str) -> bool {
    let line = line.trim();
    let lower = line.to_lowercase();
    line.starts_with(char::is_uppercase)
        && line.split_whitespace().count() <= 4
        && (lower.starts_with("reading") || TABLE_ENDS.iter().any(|end| lower.starts_with(end)))
}

fn table_rows(lines: &[&str]) -> Option<Vec<Row>> {
    let header = lines.iter().position(|l| {
        let l = l.to_lowercase();
        l.contains("topic")
            && [
                "session", "unit", "week", "lecture", "module", "s. no", "s.no", "sl",
            ]
            .iter()
            .any(|k| l.trim_start().starts_with(k))
    })?;
    let mut rows: Vec<Row> = Vec::new();
    // Column where the topic starts and where the next column starts, for the open row.
    let mut open: Option<(usize, usize)> = None;
    let mut topic_column = 0;
    // Where the column after the topics started in the rows of this page so far.
    let mut next_columns: Vec<usize> = Vec::new();
    let mut blank = 0;
    for line in &lines[header + 1..] {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            // One blank line can sit inside a row (Xpdf double-spaces tables). A
            // page break or a wide gap cannot.
            blank += 1;
            if line.contains('\u{c}') {
                next_columns.clear();
            }
            if blank >= 3 || line.contains('\u{c}') {
                open = None;
            }
            continue;
        }
        blank = 0;
        let start = line.chars().take_while(|c| *c == ' ').count();
        // "Readings" can also be a wrapped cell, so as a heading it must stand to the
        // left of the topics.
        if TABLE_ENDS
            .iter()
            .any(|end| trimmed.to_lowercase().starts_with(end))
            || (start < topic_column && is_end_heading(line))
        {
            break;
        }
        let mut cells = cells(line);
        split_number_cell(&mut cells);
        let starts_row = cells.len() > 1
            && is_number(&cells[0].1)
            && cells[1].1.starts_with(|c: char| c.is_alphanumeric());
        if starts_row {
            topic_column = cells[1].0;
            let (text, next) = match touching_column(&cells[1], &next_columns) {
                Some((width, column)) => (cells[1].1.chars().take(width).collect(), Some(column)),
                None => (cells[1].1.clone(), cells.get(2).map(|c| c.0)),
            };
            next_columns.extend(next);
            open = Some((topic_column, next.unwrap_or(usize::MAX)));
            rows.push(Row {
                label: cells[0].1.trim_end_matches('.').to_string(),
                text,
                ..Default::default()
            });
        } else if let (Some((from, to)), Some(row)) = (open, rows.last_mut()) {
            if start + 2 < from || start >= to {
                continue;
            }
            // A full topic line can touch the next column with a single space, so
            // cut at the column, unless a word runs across it.
            let chars: Vec<char> = line.chars().collect();
            let piece: String = if to < chars.len() && chars[to - 1] == ' ' {
                chars[..to].iter().collect()
            } else {
                cells[0].1.clone()
            };
            row.text.push(' ');
            row.text.push_str(piece.trim());
        }
    }
    (rows.len() >= 3).then_some(rows)
}

/// A topic that fills its column is one space away from the next cell, so the two look
/// like one. The rows above say where the next column starts, but an overfull topic can
/// push its neighbour by a character or two. Returns the length of the topic and the
/// column.
fn touching_column(
    (from, text): &(usize, String),
    next_columns: &[usize],
) -> Option<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let known = |column: usize| next_columns.iter().filter(|c| **c == column).count() >= 2;
    (1..chars.len())
        .filter(|at| chars[at - 1] == ' ')
        .flat_map(|at| next_columns.iter().map(move |column| (at, *column)))
        .filter(|(at, column)| {
            let off = (from + at).abs_diff(*column);
            // The last short word of a topic can stand there by chance.
            known(*column) && (off == 0 || (off <= 2 && chars.len() - at >= 6))
        })
        .min_by_key(|(at, column)| (from + at).abs_diff(*column))
}

/// Splits a line at runs of two or more spaces. Each cell keeps its column.
fn cells(line: &str) -> Vec<(usize, String)> {
    let mut out: Vec<(usize, String)> = Vec::new();
    let (mut spaces, mut fresh) = (0, true);
    for (column, c) in line.chars().enumerate() {
        if c == ' ' {
            spaces += 1;
            continue;
        }
        if fresh || spaces >= 2 {
            out.push((column, String::new()));
            fresh = false;
        } else if spaces == 1 {
            out.last_mut().expect("a cell is open").1.push(' ');
        }
        out.last_mut().expect("a cell is open").1.push(c);
        spaces = 0;
    }
    out
}

/// "7 Social change" with one space is still a number and a topic.
fn split_number_cell(cells: &mut Vec<(usize, String)>) {
    let Some((column, text)) = cells.first().cloned() else {
        return;
    };
    if let Some((number, rest)) = text.split_once(' ')
        && is_number(number)
        && rest.starts_with(char::is_alphabetic)
    {
        cells[0].1 = number.to_string();
        cells.insert(1, (column + number.chars().count() + 1, rest.to_string()));
    }
}

fn is_number(s: &str) -> bool {
    let s = s.trim_end_matches('.');
    !s.is_empty()
        && s.len() <= 7
        && s.starts_with(|c: char| c.is_ascii_digit())
        && s.chars().all(|c| c.is_ascii_digit() || c == '-')
}

// ---------------------------------------------------------------- unit headings

fn unit_rows(lines: &[&str]) -> Option<Vec<Row>> {
    let mut rows: Vec<Row> = Vec::new();
    for line in lines {
        let line = squeeze(line);
        if let Some((label, rest)) = unit_heading(&line) {
            rows.push(Row {
                label,
                text: rest,
                ..Default::default()
            });
        } else if let Some(row) = rows.last_mut() {
            if TABLE_ENDS
                .iter()
                .any(|end| line.to_lowercase().starts_with(end))
            {
                break;
            }
            let item = strip_marker(&line).1;
            if item.is_empty() {
                continue;
            }
            if row.text.is_empty() {
                row.text = item.to_string();
            } else {
                row.children.push(item.to_string());
            }
        }
    }
    (rows.len() >= 2).then_some(rows)
}

/// "Unit 3: Demand", "MODULE II - Demand" or "Week 4 Demand".
fn unit_heading(line: &str) -> Option<(String, String)> {
    let (word, rest) = line.split_once(' ')?;
    if ![
        "unit", "module", "week", "session", "lecture", "chapter", "part", "section", "topic",
    ]
    .contains(&word.to_lowercase().as_str())
    {
        return None;
    }
    let end = rest
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(rest.len());
    let number = &rest[..end];
    let roman = !number.is_empty() && number.chars().all(|c| matches!(c, 'I' | 'V' | 'X'));
    if !roman && !is_number(number) {
        return None;
    }
    let title = rest[end..]
        .trim_start_matches(|c: char| !c.is_alphanumeric())
        .to_string();
    Some((number.to_string(), title))
}

// ---------------------------------------------------------------- plain list

#[derive(PartialEq, Clone, Copy)]
enum Marker {
    Number,
    SubNumber,
    Bullet,
    None,
}

/// Splits "12. Text", "2) Text", "1.3 Text" or "- Text" into marker, text and label.
fn strip_marker(line: &str) -> (Marker, &str, &str) {
    let line = line.trim();
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=3).contains(&digits) {
        let after = &line[digits..];
        if let Some(rest) = after.strip_prefix(['.', ')']) {
            let more = rest.bytes().take_while(u8::is_ascii_digit).count();
            if more == 0 {
                return (Marker::Number, rest.trim(), &line[..digits]);
            }
            if let Some(text) = rest[more..].strip_prefix([' ', '.', ')']) {
                return (Marker::SubNumber, text.trim(), &line[..digits + 1 + more]);
            }
        }
    }
    for bullet in [
        "- ", "* ", "\u{2022}", "\u{25cf}", "\u{25aa}", "\u{25e6}", "o ",
    ] {
        if let Some(rest) = line.strip_prefix(bullet) {
            return (Marker::Bullet, rest.trim(), "");
        }
    }
    (Marker::None, line, "")
}

fn list_rows(lines: &[&str]) -> Vec<Row> {
    let count = |m: Marker| lines.iter().filter(|l| strip_marker(l).0 == m).count();
    let top = if count(Marker::Number) >= 2 {
        Marker::Number
    } else if count(Marker::Bullet) >= 2 {
        Marker::Bullet
    } else {
        Marker::None
    };
    let mut rows: Vec<Row> = Vec::new();
    // Whether the line above belongs to an entry, so that this one can continue it.
    let mut open = false;
    for line in lines {
        let (marker, text, label) = strip_marker(line);
        if text.is_empty() {
            open = false;
            continue;
        }
        // A second numbered list, below "Evaluation" say, holds no topics.
        if top != Marker::None
            && marker == Marker::None
            && !open
            && rows.len() >= 2
            && is_end_heading(text)
        {
            break;
        }
        let text = squeeze(text);
        if marker == top {
            let heading = top == Marker::None && (text.ends_with(':') || is_list_title(&text));
            if !heading {
                rows.push(Row {
                    label: label.to_string(),
                    text,
                    ..Default::default()
                });
                open = true;
            }
        } else if let Some(row) = rows.last_mut() {
            match marker {
                // A line right below an entry is the rest of that entry.
                Marker::None if open => {
                    let entry = row.children.last_mut().unwrap_or(&mut row.text);
                    entry.push(' ');
                    entry.push_str(&text);
                }
                Marker::None => {}
                _ => {
                    row.children.push(text);
                    open = true;
                }
            }
        }
    }
    rows
}

fn is_list_title(text: &str) -> bool {
    let words = words(text);
    words.len() <= 8
        && words
            .iter()
            .any(|w| w == "syllabus" || w == "topics" || w == "outline")
}

// ---------------------------------------------------------------- rows to topics

/// Splits one entry into a short title and the parts a video should cover.
fn to_topic(row: &Row) -> Topic {
    let mut text = squeeze(&row.text);
    let mut important = false;
    for mark in [
        "(important)",
        "(imp)",
        "(Important)",
        "(IMPORTANT)",
        "(Imp)",
        "(IMP)",
    ] {
        if text.contains(mark) {
            text = squeeze(&text.replace(mark, " "));
            important = true;
        }
    }
    let text = text
        .trim_end_matches(['-', ':', ';', ',', '.', ' '])
        .to_string();
    let head = split_head(&text);
    let listed = head.is_some() || text.contains(';');
    let (title, body) = head.map_or((None, text.as_str()), |(h, b)| (Some(h.to_string()), b));
    let mut parts: Vec<String> = split_outside_brackets(body, &[';'])
        .into_iter()
        .flat_map(|p| {
            if listed {
                split_outside_brackets(p, &[','])
            } else {
                vec![p]
            }
        })
        .map(|p| p.trim().trim_start_matches("and ").trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    let title = title.unwrap_or_else(|| {
        // "Heat; Work; Internal energy": one word is too little to search for.
        let mut title = String::new();
        for part in &parts {
            if !title.is_empty() {
                title.push_str(", ");
            }
            title.push_str(part);
            if words(&title).len() >= 3 {
                break;
            }
        }
        title
    });
    for child in &row.children {
        let inner = split_outside_brackets(child, &[';', ',']);
        parts.extend(
            inner
                .into_iter()
                .map(|p| p.trim().trim_end_matches('.').to_string())
                .filter(|p| !p.is_empty()),
        );
    }
    let mut subtopics: Vec<String> = Vec::new();
    for part in parts {
        if !terms(&part).is_empty() && !subtopics.contains(&part) {
            subtopics.push(part);
        }
    }
    if subtopics.len() == 1 && subtopics[0] == title {
        subtopics.clear();
    }
    Topic {
        title,
        subtopics,
        sessions: row.label.clone(),
        weight: 1,
        important,
    }
}

/// "Laws of motion- Inertia & Force" or "Energy: Kinetic; Potential":
/// the part before the first colon or loose dash names the topic.
fn split_head(text: &str) -> Option<(&str, &str)> {
    let mut depth = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ';' if depth == 0 => return None,
            ':' | '-' if depth == 0 => {
                let loose = c == ':' || chars.peek().is_some_and(|(_, next)| *next == ' ');
                let (head, body) = (text[..at].trim(), text[at + 1..].trim());
                if loose && !head.is_empty() && !body.is_empty() {
                    return Some((head, body));
                }
            }
            _ => {}
        }
    }
    None
}

fn split_outside_brackets<'a>(text: &'a str, separators: &[char]) -> Vec<&'a str> {
    let (mut depth, mut from) = (0, 0);
    let mut out = Vec::new();
    for (at, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            c if depth <= 0 && separators.contains(&c) => {
                out.push(&text[from..at]);
                from = at + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&text[from..]);
    out
}

/// A topic that is taught in several sessions, or listed twice in other words
/// ("Measures of central tendency", "Measuring Central Tendency"), becomes one topic at
/// its first place, with a higher weight.
fn merge_repeats(rows: Vec<Row>) -> Vec<Topic> {
    let mut topics: Vec<(Vec<String>, Vec<String>, Topic)> = Vec::new();
    for row in rows {
        let topic = to_topic(&row);
        let mut key = terms(&format!("{} {}", topic.title, topic.subtopics.join(" ")));
        key.sort();
        key.dedup();
        if key.is_empty() {
            continue;
        }
        if let Some((_, labels, first)) = topics.iter_mut().find(|(k, _, _)| *k == key) {
            first.weight += 1;
            first.important |= topic.important;
            labels.push(topic.sessions);
        } else {
            topics.push((key, vec![topic.sessions.clone()], topic));
        }
    }
    topics
        .into_iter()
        .map(|(_, labels, mut topic)| {
            topic.sessions = join_labels(&labels);
            topic
        })
        .collect()
}

/// ["1", "2", "3"] is "1-3" and ["16", "22"] is "16, 22".
fn join_labels(labels: &[String]) -> String {
    let numbers: Option<Vec<u32>> = labels.iter().map(|l| l.parse().ok()).collect();
    match numbers {
        Some(n) if n.len() > 1 && n.windows(2).all(|w| w[1] == w[0] + 1) => {
            format!("{}-{}", n[0], n[n.len() - 1])
        }
        _ => labels
            .iter()
            .filter(|l| !l.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(", "),
    }
}

fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(s: &Syllabus) -> Vec<&str> {
        s.topics.iter().map(|t| t.title.as_str()).collect()
    }

    #[test]
    fn units_with_contents_below() {
        let s = parse("Course: ECO101 - Microeconomics\n\nUnit 1: Demand\n- Law of demand\n- Elasticity, income effect\n\nUnit II - Supply\nLaw of supply\n\nReferences\nVarian, H.").unwrap();
        assert_eq!(s.course, "Microeconomics");
        assert_eq!(titles(&s), ["Demand", "Supply"]);
        assert_eq!(
            s.topics[0].subtopics,
            ["Demand", "Law of demand", "Elasticity", "income effect"]
        );
        assert_eq!(s.topics[1].sessions, "II");
    }

    #[test]
    fn numbered_list_with_wrapped_lines_and_subnumbers() {
        let s = parse("1. Dynamic programming and\n   memoisation\n2) Graphs\n2.1 Shortest paths\n2.2 Spanning trees\n").unwrap();
        assert_eq!(
            titles(&s),
            ["Dynamic programming and memoisation", "Graphs"]
        );
        assert_eq!(
            s.topics[1].subtopics,
            ["Graphs", "Shortest paths", "Spanning trees"]
        );
    }

    #[test]
    fn plain_lines_are_topics() {
        let s = parse("Thermodynamics syllabus\nZeroth law\nFirst law\nEntropy\n").unwrap();
        assert_eq!(s.course, "Thermodynamics");
        assert_eq!(titles(&s), ["Zeroth law", "First law", "Entropy"]);
    }

    #[test]
    fn commas_split_only_in_real_lists() {
        let one = to_topic(&Row {
            text: "Roles of producers, consumers and decomposers".into(),
            ..Default::default()
        });
        assert_eq!(one.title, "Roles of producers, consumers and decomposers");
        assert!(one.subtopics.is_empty());
        let many = to_topic(&Row {
            text: "Forest ecosystems- Food webs, Protected areas (Category I, II)".into(),
            ..Default::default()
        });
        assert_eq!(many.title, "Forest ecosystems");
        assert_eq!(
            many.subtopics,
            ["Food webs", "Protected areas (Category I, II)"]
        );
    }

    #[test]
    fn zero_width_space_does_not_make_a_subnumber() {
        let s = parse("13.\u{200b}Matrices\u{200b}\n14.\u{200b}3D geometry\u{200b}\n").unwrap();
        assert_eq!(titles(&s), ["Matrices", "3D geometry"]);
        assert_eq!(s.topics[1].sessions, "14");
    }

    #[test]
    fn repeats_in_other_words_become_one_topic() {
        let s = parse("Statistics Topics (July)\n1. Measures of central tendency\n2. Sampling (Important)\n3. Regression\n4. Measuring Central Tendency\n").unwrap();
        assert_eq!(s.course, "Statistics");
        assert_eq!(
            titles(&s),
            ["Measures of central tendency", "Sampling", "Regression"]
        );
        assert_eq!(s.topics[0].sessions, "1, 4");
        assert_eq!(s.topics[0].weight, 2);
        assert!(s.topics[1].important);
    }

    #[test]
    fn a_list_ends_at_the_evaluation_heading() {
        let s = parse("1. Graphs and\n   trees\n2. Sorting\n- Merge sort and\n  quick sort\n\n\u{c}Department of\nComputing\n\n3. Hashing\n\nEvaluation\n1. Mid-term exam\n2. Final exam\n").unwrap();
        assert_eq!(titles(&s), ["Graphs and trees", "Sorting", "Hashing"]);
        assert_eq!(
            s.topics[1].subtopics,
            ["Sorting", "Merge sort and quick sort"]
        );
    }

    #[test]
    fn a_topic_that_touches_the_next_column_is_cut_there() {
        let s = parse(concat!(
            "Unit  Topic                Reading\n",
            "1     Cells                Set A\n",
            "2     Tissues              Set B\n",
            "3     Organs of the plants Set C\n",
            "      and animals          Notes\n",
            // An overfull topic pushes the next cell two characters to the right.
            "4     Leaves of an old plant Set D, page 4\n",
        ))
        .unwrap();
        assert_eq!(
            titles(&s),
            [
                "Cells",
                "Tissues",
                "Organs of the plants and animals",
                "Leaves of an old plant"
            ]
        );
    }

    #[test]
    fn readings_end_a_table_but_a_wrapped_cell_does_not() {
        let s = parse(concat!(
            "Session  Topic           Compulsory      Lecturer\n",
            "No                       Readings        Name\n",
            "1        Cells           Set A           X\n",
            "2        Tissues         Set B; Further  X\n",
            "                         Readings\n",
            "3        Organs          Set C           Y\n",
            "\nReadings\n\n",
            "1. Some Book, 4th edition\n",
        ))
        .unwrap();
        assert_eq!(titles(&s), ["Cells", "Tissues", "Organs"]);
    }

    #[test]
    fn empty_input_is_an_error() {
        assert!(matches!(parse(" \n\n"), Err(Error::NoTopics)));
    }
}
