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

/// What has been read of a list.
#[derive(Default)]
struct Reading {
    lines: Vec<Line>,
    wrong: Vec<LineError>,
    copies: u64,
}

impl Reading {
    fn wrong(&mut self, line: usize, text: &str, reason: String) {
        let text = text.into();
        self.wrong.push(LineError { line, text, reason });
    }

    /// Keeps a card line, unless it asks for too many. Says whether it was kept.
    fn card(&mut self, line: usize, text: &str, section: Section, parts: Parts) -> bool {
        let (count, name, set, number) = parts;
        if self.copies + u64::from(count) > MOST_COPIES {
            let reason = format!("more than {MOST_COPIES} cards in one list");
            self.wrong(line, text, reason);
            return false;
        }
        self.copies += u64::from(count);
        self.lines.push(Line {
            line,
            text: text.into(),
            section,
            count,
            name,
            set,
            number,
        });
        true
    }
}

/// The card lines, and the lines that are neither a card, a heading, a comment nor blank. A list
/// whose first line is the header of a CSV, naming `Count` and `Name`, is read as one.
pub(crate) fn read(list: &str) -> (Vec<Line>, Vec<LineError>) {
    let list = list.trim_start_matches('\u{feff}');
    let first = list.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let header: Vec<_> = first.split(',').map(column).collect();
    let csv = ["count", "name"]
        .iter()
        .all(|c| header.iter().any(|h| h == c));
    let read = if csv { read_csv(list) } else { read_text(list) };
    (read.lines, read.wrong)
}

fn column(header: &str) -> String {
    header.trim().trim_matches('"').trim().to_lowercase()
}

fn read_text(list: &str) -> Reading {
    let mut read = Reading::default();
    let mut section = Section::Main;
    let mut commanders = false;
    for (at, text) in list.lines().enumerate() {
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
                Some(parts) => {
                    let kept = read.card(at + 1, text, section, parts);
                    commanders |= kept && section == Section::Commander;
                }
                None => read.wrong(at + 1, text, "not a count and a card name".into()),
            }
        }
    }
    read
}

/// Columns are found by their header, whatever their order, and any other is ignored.
fn read_csv(list: &str) -> Reading {
    let mut read = Reading::default();
    let mut rows = rows(list).into_iter();
    let header: Vec<_> = match rows.next() {
        Some((.., fields)) => fields.iter().map(|f| column(f)).collect(),
        None => return read,
    };
    let at = |name: &str| header.iter().position(|h| h == name);
    let [count, name, set, number, zone] =
        ["count", "name", "edition", "collector number", "zone"].map(at);
    for (line, text, fields) in rows {
        let field = |at: Option<usize>| at.and_then(|i| fields.get(i)).map_or("", |f| f.trim());
        let section = match field(zone) {
            "" => Some(Section::Main),
            zone => heading(zone),
        };
        let front = field(name).split("//").next().unwrap_or("").trim();
        let count = field(count).parse().ok().filter(|n| *n > 0);
        let some = |f: &str| (!f.is_empty()).then(|| f.to_string());
        match (count, section) {
            (Some(count), Some(section)) if !front.is_empty() => {
                let set = some(&field(set).to_lowercase());
                let parts = (count, front.into(), set, some(field(number)));
                read.card(line, text, section, parts);
            }
            (_, None) => {
                let reason = "the zone is not commander, mainboard or sideboard";
                read.wrong(line, text, reason.into());
            }
            _ => read.wrong(line, text, "not a count and a card name".into()),
        }
    }
    read
}

/// The rows of a CSV that hold anything: the line each starts on, its text and its fields. A field
/// in quotes may hold commas, line breaks, and quotes written twice.
fn rows(list: &str) -> Vec<(usize, &str, Vec<String>)> {
    let mut rows = Vec::new();
    let (mut fields, mut field, mut quoted) = (Vec::new(), String::new(), false);
    let (mut line, mut first, mut start) = (1, 1, 0);
    let mut chars = list.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' if quoted => match chars.next_if(|&(_, next)| next == '"') {
                Some(_) => field.push('"'),
                None => quoted = false,
            },
            '"' if field.is_empty() => quoted = true,
            ',' if !quoted => fields.push(std::mem::take(&mut field)),
            '\n' if !quoted => {
                fields.push(std::mem::take(&mut field));
                rows.push((first, list[start..at].trim(), std::mem::take(&mut fields)));
                line += 1;
                (first, start) = (line, at + 1);
            }
            '\r' if !quoted => {}
            c => {
                line += usize::from(c == '\n');
                field.push(c);
            }
        }
    }
    fields.push(field);
    rows.push((first, list[start..].trim(), fields));
    rows.retain(|(.., fields)| fields.iter().any(|f| !f.trim().is_empty()));
    rows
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_csv_is_read_by_its_headers_with_commas_quotes_and_line_breaks_in_fields() {
        let list = "Zone,Notes,Name,Count,Collector Number,Edition\r\n\
            commander,\"two\r\nlines\",\"Kongming, \"\"Sleeping Dragon\"\"\",1,,\r\n\
            ,,,,,\r\n\
            sideboard,,Fire // Ice,2,128,APC\r\n\
            maybeboard,,Shock,1,,\r\n\
            mainboard,,Shock,none,,";
        let (lines, wrong) = read(list);
        let got: Vec<_> = lines
            .iter()
            .map(|l| (l.line, l.section, l.count, l.name.as_str(), &l.set))
            .collect();
        assert_eq!(
            got,
            [
                (
                    2,
                    Section::Commander,
                    1,
                    "Kongming, \"Sleeping Dragon\"",
                    &None
                ),
                (5, Section::Sideboard, 2, "Fire", &Some("apc".into())),
            ]
        );
        assert_eq!(lines[1].number.as_deref(), Some("128"));
        let wrong: Vec<_> = wrong.iter().map(|w| w.line).collect();
        assert_eq!(wrong, [6, 7]);
    }
}
