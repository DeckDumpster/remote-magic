//! What a seat goes by, at a draft and at a table.

use draft::Seat;

/// What a seat is called where nothing gives its player a name.
pub fn place_name(seat: Seat) -> String {
    format!("Player {}", u32::from(seat) + 1)
}

/// What a seat is to be called: the name asked for, or else the account's, or else none. A blank
/// one asked for is refused.
pub fn seat_name(
    asked: Option<String>,
    account: Option<String>,
) -> Result<Option<String>, &'static str> {
    match asked.map(|name| name.trim().to_string()) {
        Some(name) if name.is_empty() => Err("name must not be empty"),
        asked => Ok(asked.or(account)),
    }
}

/// `name` with the first number from `from` that no other seat goes by, as `taken` says.
pub fn numbered(name: &str, from: u32, taken: impl Fn(&str) -> bool) -> String {
    let mut number = from;
    loop {
        let numbered = format!("{name} {number}");
        if !taken(&numbered) {
            return numbered;
        }
        number += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seat_goes_by_the_name_asked_for_or_else_the_accounts() {
        let some = |name: &str| Some(name.to_string());
        assert_eq!(seat_name(None, some("Ann")), Ok(some("Ann")));
        assert_eq!(seat_name(some(" Bo "), some("Ann")), Ok(some("Bo")));
        assert_eq!(seat_name(None, None), Ok(None));
        assert!(seat_name(some(" "), some("Ann")).is_err());
    }
}
