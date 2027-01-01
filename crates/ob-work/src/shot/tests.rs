use std::cell::RefCell;
use std::path::Path;

use ob_cli::Env;
use pretty_assertions::assert_eq;
use rstest::rstest;

use super::capture::{Host, Shot};
use super::execute;

#[derive(Default)]
struct Recorded(RefCell<Vec<String>>);

impl Host for Recorded {
    fn capture(&self, shot: &Shot<'_>) -> Result<(), String> {
        self.0.borrow_mut().push(format!(
            "{} {} {} {}",
            shot.scenario,
            shot.out.display(),
            shot.size,
            shot.bin.display()
        ));

        Ok(())
    }
}

fn png(path: &Path, width: u32, height: u32, changed: &[(u32, u32)]) {
    let pixels: Vec<u8> = (0..height)
        .flat_map(|row| (0..width).map(move |col| (col, row)))
        .flat_map(|at| {
            if changed.contains(&at) {
                [255, 0, 0]
            } else {
                [0, 0, 0]
            }
        })
        .collect();
    let file = std::fs::File::create(path).expect("png");
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder
        .write_header()
        .expect("header")
        .write_image_data(&pixels)
        .expect("pixels");
}

struct Root {
    dir: tempfile::TempDir,
    env: Env,
}

fn root() -> Root {
    let dir = tempfile::tempdir().expect("root");
    let base = dir.path().canonicalize().expect("root");
    std::fs::create_dir_all(base.join("w1")).expect("workspace");
    let env = Env {
        root: base.clone(),
        cwd: base.join("w1"),
        name: Some("w1".to_owned()),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };

    Root { dir, env }
}

#[rstest]
#[case::the_same(4, 4, &[], "identical")]
#[case::one_box(4, 4, &[(1, 1), (2, 3)], "differ: 2 pixels in 2x3+1+1")]
#[case::a_wider_picture(5, 4, &[], "differ: 4 pixels in 1x4+4+0\nsize: 4x4 -> 5x4")]
fn diff_reports_the_changed_region(
    #[case] width: u32,
    #[case] height: u32,
    #[case] changed: &[(u32, u32)],
    #[case] said: &str,
) {
    let root = root();
    png(&root.env.cwd.join("a.png"), 4, 4, &[]);
    png(&root.env.cwd.join("b.png"), width, height, changed);

    let got = execute(&root.env, &Recorded::default(), &["diff", "a.png", "b.png"]);

    assert_eq!(got, Ok(said.to_owned()));
}

#[test]
fn diff_refuses_two_shapes_whose_union_is_too_large() {
    let root = root();
    png(&root.env.cwd.join("a.png"), 9000, 1, &[]);
    png(&root.env.cwd.join("b.png"), 1, 9000, &[]);

    let got = execute(&root.env, &Recorded::default(), &["diff", "a.png", "b.png"]);

    assert_eq!(got, Err("9000x9000 is too large a picture".to_owned()));
}

#[test]
fn diff_reads_nothing_outside_the_workspace() {
    let root = root();
    png(&root.env.cwd.join("a.png"), 1, 1, &[]);
    png(&root.dir.path().join("out.png"), 1, 1, &[]);

    let got = execute(
        &root.env,
        &Recorded::default(),
        &["diff", "a.png", "../out.png"],
    );

    assert_eq!(
        got,
        Err(
            "files must be inside this workspace's folder or its scratch folder. ../out.png is not"
                .to_owned()
        )
    );
}

#[test]
fn gui_captures_into_the_scratch_folder() {
    let root = root();
    let host = Recorded::default();
    let base = root.env.root.display().to_string();

    let got = execute(&root.env, &host, &["gui", "many"]);

    let out = format!("{base}/.overbridge/tmp/w1/shots/many-1280x720.png");
    assert_eq!(got, Ok(out.clone()));
    assert_eq!(
        host.0.into_inner(),
        vec![format!("many {out} 1280x720 {base}/w1/target/debug/ob-gui")]
    );
}

#[rstest]
#[case::a_path_as_scenario(&["gui", "../x"], "'../x' is not a scenario name")]
#[case::a_bad_size(&["gui", "full", "--size", "0x10"], "'0x10' is not a size such as 1280x720")]
fn gui_refuses_before_it_captures(#[case] args: &[&str], #[case] why: &str) {
    let root = root();
    let host = Recorded::default();

    let got = execute(&root.env, &host, args);

    assert_eq!(got, Err(why.to_owned()));
    assert_eq!(host.0.into_inner(), Vec::<String>::new());
}
