//! The usual deck list format, read line by line.

use serde::Serialize;

/// A line that could not become a card.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LineError {
    /// Its place in the pasted text, from 1.
    pub line: usize,
    pub text: String,
    pub reason: String,
}

/// So many copies a list may ask for in all. No deck comes near it; a count past it would only
/// fill the memory of whoever makes a card of each.
const MOST_COPIES: u64 = 2000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Section {
    Commander,
    Main,
    Sideboard,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Line {
    pub line: usize,
    pub text: String,
    pub section: Section,
    pub count: u32,
    /// Only the front face, which is what Scryfall looks a card up by.
    pub name: String,
    pub set: Option<String>,
    pub number: Option<String>,
}

impl Line {
    pub fn wrong(&self, reason: String) -> LineError {
        let (line, text) = (self.line, self.text.clone());
        LineError { line, text, reason }
    }
}

/// The card lines, and the lines that are neither a card, a heading, a comment nor blank.
pub(crate) fn read(list: &str) -> (Vec<Line>, Vec<LineError>) {
    let (mut lines, mut wrong) = (Vec::new(), Vec::new());
    let mut section = Section::Main;
    let mut commanders = false;
    let mut copies = 0;
    for (at, text) in list.trim_start_matches('\u{feff}').lines().enumerate() {
        let text = text.trim();
        // Some sites export a blank line, not a heading, between the commander and the rest.
        if text.is_empty() {
            if section == Section::Commander && commanders {
                section = Section::Main;
            }
            continue;
        }
        let comment = text.strip_prefix("//").or_else(|| text.strip_prefix('#'));
        if let Some(under) = heading(comment.unwrap_or(text)) {
            section = under;
            commanders = false;
        } else if comment.is_none() {
            match card(text) {
                Some((count, ..)) if copies + u64::from(count) > MOST_COPIES => {
                    wrong.push(LineError {
                        line: at + 1,
                        text: text.into(),
                        reason: format!("more than {MOST_COPIES} cards in one list"),
                    });
                }
                Some((count, name, set, number)) => {
                    copies += u64::from(count);
                    commanders |= section == Section::Commander;
                    lines.push(Line {
                        line: at + 1,
                        text: text.into(),
                        section,
                        count,
                        name,
                        set,
                        number,
                    });
                }
                None => wrong.push(LineError {
                    line: at + 1,
                    text: text.into(),
                    reason: "not a count and a card name".into(),
                }),
            }
        }
    }
    (lines, wrong)
}

fn heading(text: &str) -> Option<Section> {
    match text.trim().trim_end_matches(':').to_lowercase().as_str() {
        "commander" => Some(Section::Commander),
        "deck" | "mainboard" => Some(Section::Main),
        "sideboard" => Some(Section::Sideboard),
        _ => None,
    }
}

type Parts = (u32, String, Option<String>, Option<String>);

fn card(text: &str) -> Option<Parts> {
    let (count, mut rest) = text.split_once(char::is_whitespace)?;
    let count = count.strip_suffix(['x', 'X']).unwrap_or(count);
    let count = count.parse().ok().filter(|n| *n > 0)?;
    // Foil and etched marks.
    while let Some((before, last)) = rest.rsplit_once(char::is_whitespace) {
        if last.len() < 3 || !last.starts_with('*') || !last.ends_with('*') {
            break;
        }
        rest = before.trim_end();
    }
    let (name, set, number) = printing(rest).unwrap_or((rest, None, None));
    let name = name.split("//").next()?.trim();
    (!name.is_empty()).then(|| (count, name.into(), set, number))
}

/// `Name (SET)` or `Name (SET) 123`.
fn printing(text: &str) -> Option<(&str, Option<String>, Option<String>)> {
    let (name, after) = text.rsplit_once(" (")?;
    let (set, number) = after.split_once(')')?;
    let number = number.trim();
    let coded = (2..=6).contains(&set.len()) && set.chars().all(|c| c.is_ascii_alphanumeric());
    if !coded || number.contains(char::is_whitespace) {
        return None;
    }
    let number = (!number.is_empty()).then(|| number.to_string());
    Some((name, Some(set.to_lowercase()), number))
}
