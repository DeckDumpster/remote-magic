//! What the page shows of a card, taken from Scryfall's card object.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    /// The oracle id, the same for every printing.
    pub oracle: String,
    pub name: String,
    #[serde(rename = "type")]
    pub type_line: String,
    pub cost: String,
    pub text: String,
    /// Power and toughness.
    pub pt: Option<[String; 2]>,
    /// Starting loyalty, of the front and of the back of a card with two.
    pub loyalty: Option<String>,
    pub back_loyalty: Option<String>,
    pub keywords: Vec<String>,
    pub image: String,
    pub back: Option<String>,
    pub art: String,
    pub back_art: Option<String>,
    pub colors: Vec<String>,
    /// The mana it can make.
    pub makes: Vec<String>,
    /// The face on the back, of a card with a picture on each side.
    pub back_face: Option<Side>,
    /// The second spell of a card that can be cast as either of two.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second: Option<Second>,
}

/// A card's second spell, and what kind of card has it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Second {
    /// `adventure`, `omen`, `prepare`, `split`, `aftermath` or `modal`.
    pub kind: String,
    pub side: Side,
}

/// What a card's other side says of itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Side {
    pub name: String,
    #[serde(rename = "type")]
    pub type_line: String,
    pub cost: String,
    pub pt: Option<[String; 2]>,
    pub colors: Vec<String>,
}

#[derive(Deserialize)]
pub(crate) struct Answer {
    pub id: String,
    pub oracle_id: Option<String>,
    flavor_name: Option<String>,
    #[serde(default)]
    layout: String,
    #[serde(flatten)]
    whole: Face,
    #[serde(default)]
    card_faces: Vec<Face>,
    #[serde(default)]
    keywords: Vec<String>,
    #[serde(default)]
    produced_mana: Vec<String>,
    #[serde(default)]
    all_parts: Vec<Part>,
}

/// What a card has itself, or, with two faces, what each face has.
#[derive(Deserialize)]
struct Face {
    name: String,
    flavor_name: Option<String>,
    type_line: Option<String>,
    mana_cost: Option<String>,
    oracle_text: Option<String>,
    power: Option<String>,
    toughness: Option<String>,
    loyalty: Option<String>,
    colors: Option<Vec<String>>,
    image_uris: Option<Pictures>,
}

#[derive(Clone, Default, Deserialize)]
struct Pictures {
    #[serde(default)]
    normal: String,
    #[serde(default)]
    art_crop: String,
}

#[derive(Deserialize)]
struct Part {
    id: String,
    component: String,
}

impl Answer {
    /// The ids of the token cards it makes.
    pub fn tokens(&self) -> impl Iterator<Item = &str> {
        let tokens = self.all_parts.iter().filter(|p| p.component == "token");
        tokens.map(|p| p.id.as_str())
    }

    pub fn is_called(&self, name: &str) -> bool {
        let faces = self.card_faces.iter();
        let names = faces.flat_map(|f| [Some(&f.name), f.flavor_name.as_ref()]);
        let whole = [Some(&self.whole.name), self.flavor_name.as_ref()];
        let front = self.whole.name.split(" // ").next();
        let mut all = whole.into_iter().chain(names).flatten().map(String::as_str);
        let name = plain(name);
        all.any(|n| plain(n) == name) || front.is_some_and(|n| plain(n) == name)
    }

    pub fn card(&self) -> Card {
        let c = &self.whole;
        let front = self.card_faces.first().unwrap_or(c);
        let pictures: Vec<_> = match &c.image_uris {
            Some(one) => vec![one.clone()],
            None => self
                .card_faces
                .iter()
                .filter_map(|f| f.image_uris.clone())
                .collect(),
        };
        let (face, back) = (pictures.first().cloned(), pictures.get(1));
        let face = face.unwrap_or_default();
        let text = c.oracle_text.clone().unwrap_or_else(|| {
            let texts = self.card_faces.iter();
            let texts = texts.map(|f| f.oracle_text.as_deref().unwrap_or_default());
            texts.collect::<Vec<_>>().join("\n//\n")
        });
        let power = c.power.as_ref().or(front.power.as_ref());
        let toughness = c.toughness.as_ref().or(front.toughness.as_ref());
        let back_face = back.and(self.card_faces.get(1)).map(Face::side);
        Card {
            oracle: self.oracle_id.clone().unwrap_or_else(|| self.id.clone()),
            back_face,
            second: self.second(),
            name: c.name.clone(),
            type_line: c
                .type_line
                .clone()
                .or_else(|| front.type_line.clone())
                .unwrap_or_default(),
            cost: c
                .mana_cost
                .clone()
                .or_else(|| front.mana_cost.clone())
                .unwrap_or_default(),
            text,
            pt: power.map(|p| [p.clone(), toughness.cloned().unwrap_or_default()]),
            loyalty: c.loyalty.clone().or_else(|| front.loyalty.clone()),
            back_loyalty: self.card_faces.get(1).and_then(|f| f.loyalty.clone()),
            keywords: self.keywords.clone(),
            image: face.normal,
            back: back.map(|p| p.normal.clone()),
            art: face.art_crop,
            back_art: back.map(|p| p.art_crop.clone()),
            colors: c
                .colors
                .clone()
                .or_else(|| front.colors.clone())
                .unwrap_or_default(),
            makes: self.produced_mana.clone(),
        }
    }
}

impl Answer {
    fn second(&self) -> Option<Second> {
        let side = self.card_faces.get(1).map(Face::side)?;
        let kind = match self.layout.as_str() {
            // An omen is laid out as an adventure is.
            "adventure" if side.type_line.contains("Omen") => "omen",
            "adventure" | "omen" | "prepare" | "split" | "aftermath" => &self.layout,
            "modal_dfc" => "modal",
            _ => return None,
        };
        let kind = kind.into();
        Some(Second { kind, side })
    }
}

impl Face {
    fn side(&self) -> Side {
        let pt = self.power.clone();
        Side {
            name: self.name.clone(),
            type_line: self.type_line.clone().unwrap_or_default(),
            cost: self.mana_cost.clone().unwrap_or_default(),
            pt: pt.map(|p| [p, self.toughness.clone().unwrap_or_default()]),
            colors: self.colors.clone().unwrap_or_else(|| {
                // Two spells on one side have only their costs to go by.
                let cost = self.mana_cost.as_deref().unwrap_or_default();
                let found = "WUBRG".chars().filter(|c| cost.contains(*c));
                found.map(String::from).collect()
            }),
        }
    }
}

/// A name as people type it: no case, punctuation or accents.
fn plain(name: &str) -> String {
    let letters = name.chars().flat_map(char::to_lowercase);
    let letters = letters.map(|c| match c {
        'á' | 'à' | 'â' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        _ => c,
    });
    letters.filter(|c| c.is_alphanumeric()).collect()
}
