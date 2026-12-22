//! The parser against two openly licensed syllabi: a session table that came out of
//! a PDF (read by Poppler and by Xpdf), and a course document with a numbered topic
//! list. Sources, licences and changes are in fixtures/README.md.

use syllabreel_core::topics;

const TABLE: &str = include_str!("../../../fixtures/anthropology.txt");
const TABLE_XPDF: &str = include_str!("../../../fixtures/anthropology.xpdf.txt");
const LIST: &str = include_str!("../../../fixtures/open-source-course.txt");

#[test]
fn course_outline_table() {
    let s = topics::parse(TABLE).unwrap();
    assert_eq!(s.course, "Anthropology, An Introduction");
    let got: Vec<(&str, &str)> = s
        .topics
        .iter()
        .map(|t| (t.sessions.as_str(), t.title.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            ("1-2", "What is anthropology? Key concepts"),
            ("3", "Four fields of anthropology"),
            ("4", "The story of human evolution"),
            ("5", "The body in different societies and cultures"),
            ("6", "Inequality"),
            ("7-8", "Exchange"),
            ("9", "Social organisation"),
            ("10", "Hunter-gatherers and human social flexibility"),
            ("11", "Ritual and symbolism"),
            ("12", "Relationships and identity"),
            ("13", "House and home as understood in different societies"),
        ]
    );
    assert!(s.topics[4].important);
    let exchange = &s.topics[5];
    assert_eq!(exchange.weight, 2);
    assert_eq!(
        exchange.subtopics,
        ["Gift Exchange", "Kinship", "Household"]
    );
    // Text from the readings and lecturer columns, or from below the table, must not
    // leak in.
    let all = serde_json::to_string(&s).unwrap();
    for leak in ["Eriksen", "Graeber", "Lecturer", "Notes", "Pluto"] {
        assert!(!all.contains(leak), "{leak} leaked into the topics");
    }
}

#[test]
fn both_pdf_readers_give_the_same_topics() {
    assert_eq!(
        topics::parse(TABLE).unwrap(),
        topics::parse(TABLE_XPDF).unwrap()
    );
}

#[test]
fn numbered_topic_list() {
    let s = topics::parse(LIST).unwrap();
    let got: Vec<&str> = s.topics.iter().map(|t| t.title.as_str()).collect();
    // The numbered list below "Evaluation" and the page header are not topics.
    assert_eq!(
        got,
        [
            "Introduction to Open source",
            "Version control with Git and GitHub",
            "Text formatting with Markdown",
            "Dashboarding project",
            "Open-source software code archiving",
        ]
    );
    assert_eq!(s.topics[3].sessions, "4");
    assert_eq!(
        s.topics[3].subtopics,
        [
            "setting up the working environment",
            "understanding and exploring the data",
            "building the interactive dashboard",
        ]
    );
}
