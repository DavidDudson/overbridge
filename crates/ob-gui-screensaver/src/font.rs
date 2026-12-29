//! A 3 by 5 pixel font with a dark outline. M, N and W are wider so they read.

use crate::palette::{self, Colour};
use crate::pen::{self, Point};
use crate::surface::{Image, Sprite, SpriteKey, Sprites, Surface};

/// Each digit is one row of three bits.
const NARROW: [(char, &str); 37] = [
    ('A', "25755"),
    ('B', "65656"),
    ('C', "34443"),
    ('D', "65556"),
    ('E', "74647"),
    ('F', "74644"),
    ('G', "34553"),
    ('H', "55755"),
    ('I', "72227"),
    ('J', "11152"),
    ('K', "55655"),
    ('L', "44447"),
    ('O', "75557"),
    ('P', "65644"),
    ('Q', "25563"),
    ('R', "65655"),
    ('S', "34216"),
    ('T', "72222"),
    ('U', "55557"),
    ('V', "55552"),
    ('X', "55255"),
    ('Y', "55222"),
    ('Z', "71247"),
    ('0', "75557"),
    ('1', "26227"),
    ('2', "71747"),
    ('3', "71717"),
    ('4', "55711"),
    ('5', "74717"),
    ('6', "74757"),
    ('7', "71111"),
    ('8', "75757"),
    ('9', "75717"),
    ('-', "00700"),
    (' ', "00000"),
    ('^', "02500"),
    ('%', "51245"),
];

const WIDE: [(char, [&str; 5]); 3] = [
    ('M', ["10001", "11011", "10101", "10001", "10001"]),
    ('N', ["1001", "1101", "1011", "1001", "1001"]),
    ('W', ["10001", "10001", "10101", "11011", "10001"]),
];

/// The lit pixels of a character, and its width. An unknown one is blank.
fn glyph(letter: char) -> (u8, Vec<(u8, u8)>) {
    let letter = letter.to_ascii_uppercase();
    if let Some((_, rows)) = WIDE.iter().find(|(known, _)| *known == letter) {
        let width = rows.first().map_or(0, |row| row.len());
        let lit = (0..).zip(rows).flat_map(|(down, row)| {
            (0..)
                .zip(row.chars())
                .filter(|(_, bit)| *bit == '1')
                .map(move |(across, _)| (across, down))
        });
        return (u8::try_from(width).unwrap_or(0), lit.collect());
    }
    let rows = NARROW
        .iter()
        .find(|(known, _)| *known == letter)
        .map_or("00000", |(_, rows)| rows);
    let lit = (0..).zip(rows.chars()).flat_map(|(down, row)| {
        let bits = row.to_digit(8).unwrap_or(0);
        [(0, 4), (1, 2), (2, 1)]
            .into_iter()
            .filter(move |(_, bit)| bits & bit != 0)
            .map(move |(across, _)| (across, down))
    });
    (3, lit.collect())
}

/// Width of the text in pixels, outline aside.
#[must_use]
pub fn width(text: &str) -> u32 {
    text.chars()
        .fold(0_u32, |sum, letter| {
            sum.saturating_add(u32::from(glyph(letter).0))
                .saturating_add(1)
        })
        .saturating_sub(1)
}

fn letters(image: &mut Image, text: &str, origin: Point, colour: Colour) {
    let mut left = origin.across;
    for letter in text.chars() {
        let (wide, lit) = glyph(letter);
        for (across, down) in lit {
            pen::dot(
                image,
                Point::new(left + f64::from(across), origin.down + f64::from(down)),
                colour,
            );
        }
        left += f64::from(wide) + 1.0;
    }
}

fn word(sprites: &mut Sprites, text: &str, colour: Colour) -> Sprite {
    let key = SpriteKey::Word {
        text: text.to_owned(),
        colour,
    };
    sprites.get_or(key, || {
        let mut image = Image::new(width(text).saturating_add(2), 7);
        for (across, down) in [
            (0, 1),
            (2, 1),
            (1, 0),
            (1, 2),
            (0, 0),
            (2, 2),
            (0, 2),
            (2, 0),
        ] {
            let origin = Point::new(f64::from(across), f64::from(down));
            letters(&mut image, text, origin, palette::BLACK);
        }
        letters(&mut image, text, Point::new(1.0, 1.0), colour);
        image
    })
}

/// Write `text` with its top left at `at`.
pub fn write<S: Surface + ?Sized>(
    onto: &mut S,
    sprites: &mut Sprites,
    text: &str,
    at: Point,
    colour: Colour,
) {
    let sprite = word(sprites, text, colour);
    let left = pen::whole(at.across).saturating_sub(1);
    onto.sprite(
        &sprite,
        left,
        pen::whole(at.down).saturating_sub(1),
        u8::MAX,
    );
}

/// Write `text` centred across `at`.
pub fn write_centred<S: Surface + ?Sized>(
    onto: &mut S,
    sprites: &mut Sprites,
    text: &str,
    at: Point,
    colour: Colour,
) {
    let left = at.moved(-f64::from(width(text)) / 2.0, 0.0);
    write(onto, sprites, text, left, colour);
}
