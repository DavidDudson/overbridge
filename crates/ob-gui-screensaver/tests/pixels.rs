//! Fixed frames rasterised. The pixel counts and pictures were read off the design's own engine.

use std::sync::Arc;

use ob_gui_screensaver::body::{Body, Scene};
use ob_gui_screensaver::craft::{self, Craft, Hull, Race, Stride};
use ob_gui_screensaver::effect::{self, Dithered, Mark};
use ob_gui_screensaver::{
    Area, DrawList, Image, Op, Point, Sprites, Surface as _, font, palette, sky,
};
use rstest::rstest;

fn painted(image: &Image) -> usize {
    image
        .rgba()
        .skip(3)
        .step_by(4)
        .filter(|alpha| *alpha != 0)
        .count()
}

/// One row per pixel row: `.` clear, `#` outline, `a` state light, `o` anything else.
fn picture(image: &Image) -> Vec<String> {
    (0..image.height())
        .map(|row| {
            (0..image.width())
                .map(|col| {
                    let [col, row] = [col, row].map(|side| i32::try_from(side).unwrap_or(i32::MAX));
                    match image.get(col, row) {
                        None => '.',
                        Some(palette::BLACK) => '#',
                        Some(palette::SKY_BLUE) => 'a',
                        Some(_) => 'o',
                    }
                })
                .collect()
        })
        .collect()
}

#[test]
fn a_scout_is_mirrored_outlined_and_carries_its_state_light() {
    let mut sprites = Sprites::default();
    let scout = craft::sprite(
        &mut sprites,
        Race::Tallybacks,
        Hull::Scout,
        0,
        palette::SKY_BLUE,
    );
    let rows: Vec<_> = picture(scout.image())
        .into_iter()
        .skip(5)
        .take(13)
        .collect();
    assert_eq!(
        rows,
        [
            ".........##............",
            "......#.#oo#.#.........",
            ".....#o#oooo#o#.##.....",
            ".....##ooooooo##oo#....",
            "....#ooooaaooo#oo#.....",
            ".....#oooooooooooo#....",
            "....#oooooooooo##o#....",
            ".....#oooooooooooo#....",
            "....#ooooaaooo#oo#.....",
            ".....##ooooooo##oo#....",
            ".....#o#oooo#o#.##.....",
            "......#.#oo#.#.........",
            ".........##............",
        ]
    );
}

#[rstest]
#[case(Race::Tallybacks, 139, 658, 118)]
#[case(Race::Wardclaws, 144, 590, 108)]
#[case(Race::Weavers, 144, 673, 104)]
#[case(Race::Haulwhales, 146, 638, 116)]
#[case(Race::Drifters, 160, 716, 112)]
#[case(Race::Quillwings, 128, 558, 116)]
#[case(Race::Stonekin, 148, 549, 138)]
fn each_race_has_its_own_scout_mother_ship_and_face(
    #[case] race: Race,
    #[case] scout: usize,
    #[case] mother: usize,
    #[case] face: usize,
) {
    let mut sprites = Sprites::default();
    let mut hull =
        |hull| painted(craft::sprite(&mut sprites, race, hull, 0, palette::SKY_BLUE).image());
    assert_eq!(
        (hull(Hull::Scout), hull(Hull::Mother(Stride::Rest))),
        (scout, mother)
    );
    let mut image = Image::new(20, 20);
    craft::face(&mut image, race, Point::new(10.0, 10.0));
    assert_eq!(painted(&image), face);
}

#[rstest]
#[case(Body::Plan, 303)]
#[case(Body::Implement, 1083)]
#[case(Body::CheckQueue, 849)]
#[case(Body::Lint, 322)]
#[case(Body::Typecheck, 310)]
#[case(Body::Format, 561)]
#[case(Body::Test, 267)]
#[case(Body::Build, 561)]
#[case(Body::Other, 148)]
#[case(Body::Icebox, 405)]
#[case(Body::Review, 657)]
#[case(Body::PullRequest, 435)]
#[case(Body::Ci, 538)]
#[case(Body::AiReview, 766)]
#[case(Body::HumanReview, 678)]
#[case(Body::Merge, 2401)]
fn each_body_paints_its_own_shape(#[case] body: Body, #[case] pixels: usize) {
    let mut image = Image::new(128, 128);
    let scene = Scene {
        clock: 0.0,
        busy: true,
        failing: true,
        away: 0.5,
    };
    body.draw(
        &mut image,
        &mut Sprites::default(),
        Point::new(64.0, 64.0),
        &scene,
    );
    assert_eq!(painted(&image), pixels);
}

#[test]
fn the_font_draws_wide_and_narrow_letters() {
    let mut image = Image::new(12, 7);
    font::write(
        &mut image,
        &mut Sprites::default(),
        "M1",
        Point::new(1.0, 1.0),
        palette::WHITE,
    );
    assert_eq!(
        picture(&image),
        [
            "###.######..",
            "#o###o##o#..",
            "#oo#oo#oo#..",
            "#o#o#o##o#..",
            "#o###o##o##.",
            "#o#.#o#ooo#.",
            "###.#######.",
        ]
    );
    assert_eq!(font::width("MNW 4"), 5 + 1 + 4 + 1 + 5 + 1 + 3 + 1 + 3);
}

#[test]
fn a_frame_rasterises_as_painting_straight_on_would() {
    let paint = |onto: &mut dyn ob_gui_screensaver::Surface, sprites: &mut Sprites| {
        let pods = [(Race::Weavers, Point::new(10.0, 40.0))];
        let craft = Craft {
            race: Race::Stonekin,
            hull: Hull::Mother(Stride::Fore),
            at: Point::new(48.0, 40.0),
            angle: 0.6,
            load: Some(80.0),
            light: palette::AMBER,
            phase: 0.0,
            pods: &pods,
        };
        craft::draw(onto, sprites, &craft, 0.0);
    };
    let (mut list, mut direct) = (DrawList::default(), Image::new(96, 80));
    let mut sprites = Sprites::default();
    paint(&mut list, &mut sprites);
    paint(&mut direct, &mut sprites);
    let mut rendered = Image::new(96, 80);
    list.render(&mut rendered);
    assert_eq!(rendered, direct);
    let hulls = list
        .ops()
        .iter()
        .filter(|op| matches!(op, Op::Sprite { .. }))
        .count();
    assert_eq!(hulls, 1);
}

#[test]
fn the_same_sprite_is_drawn_once() {
    let mut sprites = Sprites::default();
    let first = sky::backdrop(&mut sprites, 64, 36);
    assert!(Arc::ptr_eq(
        first.image(),
        sky::backdrop(&mut sprites, 64, 36).image()
    ));
    assert_eq!(painted(first.image()), 64 * 36);
}

#[rstest]
#[case::gone(0.0, 0)]
#[case::half(0.5, 32)]
#[case::whole(1.0, 64)]
fn a_dithered_surface_lets_through_its_share(#[case] shown: f64, #[case] pixels: usize) {
    let area = Area {
        left: 0,
        top: 0,
        width: 8,
        height: 8,
    };
    let mut quads = Image::new(8, 8);
    Dithered::new(&mut quads, shown).rect(area, palette::WHITE.into());
    let mut solid = Image::new(8, 8);
    solid.rect(area, palette::WHITE.into());
    let mut list = DrawList::default();
    let sprite = sky::backdrop(&mut Sprites::default(), 8, 8);
    Dithered::new(&mut list, shown).sprite(&sprite, 0, 0, u8::MAX);
    let mut stamped = Image::new(8, 8);
    list.render(&mut stamped);
    assert_eq!((painted(&quads), painted(&stamped)), (pixels, pixels));
}

#[rstest]
#[case(Mark::Question, palette::AMBER)]
#[case(Mark::Failing, palette::RED)]
#[case(Mark::Conflict, palette::PURPLE)]
fn each_mark_has_its_colour(#[case] mark: Mark, #[case] colour: palette::Colour) {
    let mut image = Image::new(11, 11);
    effect::bubble(&mut image, Point::new(5.0, 5.0), mark);
    assert_eq!(image.get(2, 2), Some(colour));
}

#[rstest]
#[case::whole_centre(640, 320.0, [(584, 175), (56, 175), (320, 307), (468, 175)])]
#[case::half_pixel_centre(640, 320.5, [(585, 175), (57, 175), (321, 307), (469, 175)])]
fn both_orbits_are_one_bitmap_dotted_round_the_centre(
    #[case] width: u32,
    #[case] across: f64,
    #[case] dots: [(i32, i32); 4],
) {
    let mut sprites = Sprites::default();
    let mut paint = |list: &mut DrawList, across| {
        let centre = Point::new(across, 175.0);
        sky::orbits(list, &mut sprites, centre, (width, 360), 0.0);
    };
    // a bitmap cached for another part of a pixel must not be reused
    paint(&mut DrawList::default(), across + 0.5);
    let mut list = DrawList::default();
    paint(&mut list, across);
    let mut image = Image::new(width, 360);
    list.render(&mut image);

    let bitmaps = list
        .ops()
        .iter()
        .filter(|op| matches!(op, Op::Sprite { .. }))
        .count();
    assert_eq!(bitmaps, 1);
    assert_eq!(
        dots.map(|(col, row)| image.get(col, row)),
        [Some(palette::ORBIT); 4]
    );
}

#[test]
fn only_the_current_backdrop_is_kept() {
    let mut sprites = Sprites::default();
    let old = sky::backdrop(&mut sprites, 64, 36);
    let current = sky::backdrop(&mut sprites, 32, 18);
    assert_eq!(Arc::strong_count(old.image()), 1);
    assert_eq!(Arc::strong_count(current.image()), 2);
}
