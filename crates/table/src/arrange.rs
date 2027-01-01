//! Arranging a board by hand: sliding cards along it, and tidying it again. It follows `slide` and
//! `tidy` in `mockup/page.js`.

use std::collections::BTreeSet;

use record::{ObjectId, Seat, State, ZoneKind};
use serde::{Deserialize, Serialize};

use crate::moves::{renumber, stack_of};
use crate::{Refusal, board, visible};

/// Cards of one board, each to its own spot. The slid cards lie on top.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Slide {
    /// Whose board. Spots are fractions of it, the way up that seat sees it.
    pub seat: Seat,
    pub cards: Vec<(ObjectId, [f64; 2])>,
    /// Where that board's other cards are drawn now, kept if the board is not yet arranged.
    #[serde(default)]
    pub others: Vec<(ObjectId, [f64; 2])>,
}

impl Slide {
    pub(crate) fn apply(&self, by: Seat, state: &mut State) -> Result<Vec<ObjectId>, Refusal> {
        if !state.players.contains_key(&self.seat) {
            return Err(Refusal::NoSuchSeat);
        }
        let mut named = BTreeSet::new();
        for (id, at) in &self.cards {
            let o = visible(state, by, *id)?;
            if !named.insert(*id) {
                return Err(Refusal::NamedTwice);
            }
            if o.zone != ZoneKind::Battlefield || o.controller != self.seat || board::attached(o) {
                return Err(Refusal::WrongZone);
            }
            if !board::on_board(at) {
                return Err(Refusal::NoSuchSpot);
            }
        }
        for (id, at) in &self.others {
            visible(state, by, *id)?;
            if !board::on_board(at) {
                return Err(Refusal::NoSuchSpot);
            }
        }
        let ids: Vec<_> = self.cards.iter().map(|(id, _)| *id).collect();
        if !board::arranged(state, self.seat) {
            board::hold(state, self.seat, &self.others, &ids);
        }
        let mut pile = stack_of(state, ZoneKind::Battlefield, self.seat);
        pile.retain(|id| !named.contains(id));
        pile.extend(&ids);
        renumber(state, &pile);
        for (id, at) in &self.cards {
            board::put(state, *id, *at);
        }
        board::settle(state);
        Ok(ids)
    }
}

/// Takes every card of a board off its spot, so that they group by kind again. Says which.
pub(crate) fn tidy(seat: Seat, state: &mut State) -> Result<Vec<ObjectId>, Refusal> {
    if !state.players.contains_key(&seat) {
        return Err(Refusal::NoSuchSeat);
    }
    let mut tidied = Vec::new();
    for (id, o) in &mut state.objects {
        let there = o.zone == ZoneKind::Battlefield && o.controller == seat;
        if there && o.facts.remove(board::POSITION).is_some() {
            tidied.push(*id);
        }
    }
    Ok(tidied)
}
