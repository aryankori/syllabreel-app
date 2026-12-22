//! Turns a topic into two search phrases.

use crate::{
    Topic,
    text::{terms, words},
};

const MAX_WORDS: usize = 10;

/// The first phrase is the topic with its first parts. The second has the parts
/// that did not fit and the course name, and asks for a lecture.
pub fn queries(topic: &Topic, course: &str) -> Vec<String> {
    let title = without_brackets(&topic.title);
    let mut first = title.clone();
    let mut second = title;
    for whole in &topic.subtopics {
        let part = without_brackets(whole);
        let fits = words(&first).len() + words(&part).len() <= MAX_WORDS;
        if fits && !adds_nothing(&part, &first) {
            first = format!("{first} {part}");
        } else if !adds_nothing(whole, &first) {
            // What is in brackets can be the point: "Rocks (Igneous & Metamorphic)".
            second = format!("{second} {whole}");
        }
    }
    if let Some((_, inside)) = topic.title.split_once('(') {
        second = format!("{second} {inside}");
    }
    // "Periodic Table" is clear on its own; "Chemistry" needs the course.
    if terms(&first).len() < 2 {
        first = with_course(&first, course);
    }
    vec![
        tidy(&first),
        format!("{} lecture", tidy(&with_course(&second, course))),
    ]
}

fn with_course(phrase: &str, course: &str) -> String {
    if adds_nothing(phrase, course) {
        course.to_string()
    } else {
        format!("{phrase} {course}")
    }
}

/// True when every word of `part` is already in `phrase`.
fn adds_nothing(part: &str, phrase: &str) -> bool {
    let said = terms(phrase);
    terms(part).iter().all(|t| said.contains(t))
}

fn without_brackets(text: &str) -> String {
    let mut depth = 0;
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            c if depth <= 0 => out.push(c),
            _ => {}
        }
    }
    out
}

fn tidy(text: &str) -> String {
    text.replace([',', ';', ':', '&', '(', ')'], " ")
        .split_whitespace()
        .take(MAX_WORDS + 4)
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_topics_get_the_course_name() {
        assert_eq!(
            queries(&Topic::new("Chemistry"), "Organic Chemistry"),
            ["Organic Chemistry", "Organic Chemistry lecture"]
        );
        assert_eq!(
            queries(&Topic::new("Periodic Table"), "Organic Chemistry"),
            ["Periodic Table", "Periodic Table Organic Chemistry lecture"]
        );
    }

    #[test]
    fn parts_are_shared_between_the_two_phrases() {
        let topic = Topic {
            subtopics: [
                "Rain & Snow",
                "Groundwater System",
                "Cloud Formation",
                "Surface Runoff",
            ]
            .map(String::from)
            .to_vec(),
            ..Topic::new("Water Cycle on Earth")
        };
        assert_eq!(
            queries(&topic, "Geography"),
            [
                "Water Cycle on Earth Rain Snow Groundwater System Cloud Formation",
                "Water Cycle on Earth Surface Runoff Geography lecture"
            ]
        );
    }

    #[test]
    fn brackets_go_into_the_second_phrase() {
        let q = queries(
            &Topic::new("Digestive System (Stomach, intestine)"),
            "Biology",
        );
        assert_eq!(
            q,
            [
                "Digestive System",
                "Digestive System Stomach intestine Biology lecture"
            ]
        );
    }
}
