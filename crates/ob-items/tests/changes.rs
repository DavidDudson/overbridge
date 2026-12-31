use ob_items::{Change, Edit, FileText, Item, Kind, Status, changes, default_limit, enclosing};
use ob_provider_rust_syntax::RUST;
use ob_provider_typescript_syntax::{TSX, TYPESCRIPT};
use ob_syntax::Languages;
use ob_units::Bytes;
use pretty_assertions::assert_eq;
use rstest::rstest;

const LANGUAGES: Languages = Languages::new(&[RUST, TYPESCRIPT, TSX]);

/// `Status[edit] old -> new[?]`, a side written `path:container::name`.
fn show(change: &Change) -> String {
    let side = |at: &Option<ob_items::Located>| {
        at.as_ref().map_or_else(String::new, |at| {
            let container = if at.item.container.is_empty() {
                String::new()
            } else {
                format!("{}::", at.item.container)
            };
            format!("{}:{container}{}", at.path, at.item.name)
        })
    };
    let edit = match change.edit {
        Some(Edit::Signature) => "[signature]",
        Some(Edit::Body) => "[body]",
        None => "",
    };
    let guess = if change.guess { " ?" } else { "" };
    format!(
        "{:?}{edit} {} -> {}{guess}",
        change.status,
        side(&change.old),
        side(&change.new)
    )
}

fn one(path: &str, old: &str, new: &str) -> Vec<String> {
    let file = FileText {
        old_path: path,
        new_path: path,
        old: Some(old),
        new: Some(new),
    };
    changes(LANGUAGES, &[file], default_limit())
        .into_iter()
        .flat_map(|found| found.unwrap_or_default().changes)
        .map(|change| show(&change))
        .collect()
}

#[rstest]
#[case::one_tuple("fn a() -> (u8,) {}", "fn a() -> (u8) {}", &["Changed[signature] x.rs:a -> x.rs:a"])]
#[case::extern_block("extern \"C\" { fn a(); }", "extern \"C\" { fn a(x: u8); }", &["Changed[signature] x.rs:extern::a -> x.rs:extern::a"])]
#[case::added("fn a() {}", "fn a() {}\nfn b() {}", &["Added  -> x.rs:b"])]
#[case::removed("fn a() {}\nstruct S;", "fn a() {}", &["Removed x.rs:S -> "])]
#[case::body("fn a() -> u32 { 1 }", "fn a() -> u32 { 2 }", &["Changed[body] x.rs:a -> x.rs:a"])]
#[case::signature("fn a(x: u8) {}", "fn a(x: u16) {}", &["Changed[signature] x.rs:a -> x.rs:a"])]
#[case::attribute("struct S;", "#[derive(Debug)]\nstruct S;", &["Changed[signature] x.rs:S -> x.rs:S"])]
#[case::fields("enum E { A }", "enum E { A, B }", &["Changed[body] x.rs:E -> x.rs:E"])]
#[case::layout_and_comments("fn a(x: u8, y: u8) {}", "// hi\nfn a(\n    x: u8,\n    y: u8,\n) {\n    // why\n}", &[])]
#[case::reordered("fn a() {}\nfn b() {}", "fn b() {}\nfn a() {}", &[])]
#[case::renamed("fn a(x: u8) -> u8 { x + 1 }", "fn b(x: u8) -> u8 { x + 1 }", &["Renamed x.rs:a -> x.rs:b"])]
#[case::too_small_to_rename("fn a() {}", "fn b() {}", &["Removed x.rs:a -> ", "Added  -> x.rs:b"])]
#[case::moved_to_module(
    "fn a() { work(1) }",
    "mod m {\n fn a() { work(1) }\n}",
    &["Moved x.rs:a -> x.rs:m::a"]
)]
#[case::method_added_to_impl(
    "impl S { fn a(&self) {} }",
    "impl S { fn a(&self) {}\n fn b(&self) {} }",
    &["Added  -> x.rs:S::b"]
)]
#[case::method_body(
    "impl Display for S { fn a(&self) { one() } }",
    "impl Display for S { fn a(&self) { two() } }",
    &["Changed[body] x.rs:Display for S::a -> x.rs:Display for S::a"]
)]
#[case::renamed_impl_keeps_methods(
    "struct A;\nimpl A { fn get(&self) -> u8 { self.0 } }",
    "struct B;\nimpl B { fn get(&self) -> u8 { self.0 } }",
    &["Removed x.rs:A -> ", "Added  -> x.rs:B", "Renamed x.rs:A -> x.rs:B"]
)]
fn rust_changes(#[case] old: &str, #[case] new: &str, #[case] expected: &[&str]) {
    assert_eq!(one("x.rs", old, new), expected);
}

#[rstest]
#[case::global(
    "declare global { interface W { a: string } }",
    "declare global { interface W { a: number } }",
    &["Changed[body] x.ts:global::W -> x.ts:global::W"]
)]
#[case::field_method("class C {}", "class C { run = () => 1; }", &["Added  -> x.ts:C::run"])]
#[case::one_of_two_declarators(
    "const a = () => 1, b = () => 2;",
    "const a = () => 1, b = () => 3;",
    &["Changed[body] x.ts:b -> x.ts:b"]
)]
#[case::added("function a() {}", "function a() {}\ninterface I {}", &["Added  -> x.ts:I"])]
#[case::removed("type T = number;\nenum E { A }", "enum E { A }", &["Removed x.ts:T -> "])]
#[case::body("export const a = () => 1;", "export const a = () => 2;", &["Changed[body] x.ts:a -> x.ts:a"])]
#[case::signature("function a(x: number) {}", "function a(x: string) {}", &["Changed[signature] x.ts:a -> x.ts:a"])]
#[case::exported("function a() {}", "export function a() {}", &["Changed[signature] x.ts:a -> x.ts:a"])]
#[case::decorator(
    "class C { run() {} }",
    "class C { @log()\n run() {} }",
    &["Changed[signature] x.ts:C::run -> x.ts:C::run"]
)]
#[case::renamed(
    "const a = (x: number) => x + 1;",
    "const b = (x: number) => x + 1;",
    &["Renamed x.ts:a -> x.ts:b"]
)]
#[case::renamed_class(
    "class A { go() { return 1; } }",
    "class B { go() { return 1; } }",
    &["Renamed x.ts:A -> x.ts:B"]
)]
#[case::moved_between_classes(
    "class A { go() { return this.n + 1; } }\nclass B {}",
    "class A {}\nclass B { go() { return this.n + 1; } }",
    &["Moved x.ts:A::go -> x.ts:B::go"]
)]
#[case::template_text("const a = () => `x y`;", "const a = () => `x  y`;", &["Changed[body] x.ts:a -> x.ts:a"])]
fn typescript_changes(#[case] old: &str, #[case] new: &str, #[case] expected: &[&str]) {
    assert_eq!(one("x.ts", old, new), expected);
}

#[rstest]
#[case::identical(
    "fn total(v: &[u8]) -> u32 { v.iter().map(|x| u32::from(*x)).sum() }",
    &["Moved a.rs:total -> b.rs:total"]
)]
#[case::edited(
    "fn total(v: &[u8]) -> u32 { v.iter().map(|x| u32::from(*x)).product() }",
    &["Moved[body] a.rs:total -> b.rs:total ?"]
)]
#[case::edited_and_renamed(
    "fn sum(v: &[u8]) -> u32 { v.iter().map(|x| u32::from(*x)).product() }",
    &["Moved[body] a.rs:total -> b.rs:sum ?"]
)]
#[case::unrelated(
    "fn greet(name: &str) { println!(\"hello {name}\"); }",
    &["Removed a.rs:total -> ", "Added  -> b.rs:greet"]
)]
fn moves_across_files(#[case] new: &str, #[case] expected: &[&str]) {
    let old = "fn total(v: &[u8]) -> u32 { v.iter().map(|x| u32::from(*x)).sum() }";
    let files = [
        FileText {
            old_path: "a.rs",
            new_path: "a.rs",
            old: Some(old),
            new: None,
        },
        FileText {
            old_path: "b.rs",
            new_path: "b.rs",
            old: None,
            new: Some(new),
        },
    ];
    let shown: Vec<String> = changes(LANGUAGES, &files, default_limit())
        .into_iter()
        .flat_map(|found| found.unwrap_or_default().changes)
        .map(|change| show(&change))
        .collect();
    assert_eq!(shown, expected);
}

#[test]
fn a_similar_rename_in_place_is_a_guess() {
    let old = "fn a(v: u32) -> u32 { let w = v * 2; w + v + 7 }";
    let new = "fn b(v: u32) -> u32 { let w = v * 2; w + v + 9 }";
    assert_eq!(one("x.rs", old, new), ["Renamed[body] x.rs:a -> x.rs:b ?"]);
}

#[test]
fn a_renamed_file_keeps_its_items_in_place() {
    let file = FileText {
        old_path: "a.rs",
        new_path: "b.rs",
        old: Some("fn a() {}"),
        new: Some("fn a() {}"),
    };
    let found = changes(LANGUAGES, &[file], default_limit());
    assert_eq!(
        found
            .first()
            .and_then(Option::as_ref)
            .map(|file| { (file.changes.len(), names(&file.old), names(&file.new),) }),
        Some((0, vec!["a"], vec!["a"]))
    );
}

#[rstest]
#[case::broken_old("x.rs", "fn a( {", "fn a() {}")]
#[case::broken_new("x.ts", "function a() {}", "function a( {")]
#[case::other_language("x.py", "def a(): pass", "def b(): pass")]
fn a_file_that_cannot_be_read_has_no_list(
    #[case] path: &str,
    #[case] old: &str,
    #[case] new: &str,
) {
    let files = [
        FileText {
            old_path: path,
            new_path: path,
            old: Some(old),
            new: Some(new),
        },
        FileText {
            old_path: "y.rs",
            new_path: "y.rs",
            old: None,
            new: Some("fn y() {}"),
        },
    ];
    let result = changes(LANGUAGES, &files, default_limit());
    assert_eq!(result.first(), Some(&None));
    assert_eq!(
        result
            .get(1)
            .and_then(|found| found.as_ref().map(|file| file.changes.len())),
        Some(1)
    );
}

fn names(items: &[Item]) -> Vec<&str> {
    items.iter().map(|item| item.name.as_str()).collect()
}

/// The items of one new file, or `None` when it cannot be read.
fn outline(path: &str, source: &str, limit: Bytes) -> Option<Vec<Item>> {
    let file = FileText {
        old_path: path,
        new_path: path,
        old: None,
        new: Some(source),
    };
    changes(LANGUAGES, &[file], limit)
        .pop()
        .flatten()
        .map(|found| found.new)
}

#[test]
fn a_side_over_the_limit_has_no_items() {
    assert_eq!(outline("x.rs", "fn a() {}", Bytes::from(8)), None);
    assert_eq!(
        outline("x.rs", "fn a() {}", Bytes::from(9)).map(|items| items.len()),
        Some(1)
    );
}

#[test]
fn the_innermost_item_encloses_a_line() {
    let source = "export class C {\n  @log()\n  run() {\n    return 1;\n  }\n}\nconst x = 1;\n";
    let items = outline("x.tsx", source, default_limit()).unwrap_or_default();
    let at =
        |line| enclosing(&items, line).map(|item| (item.kind, item.name.as_str(), item.header));
    assert_eq!(at(2), Some((Kind::Method, "run", 3)));
    assert_eq!(at(6), Some((Kind::Class, "C", 1)));
    assert_eq!(at(7), None);
}

#[test]
fn status_of_an_added_item() {
    let file = FileText {
        old_path: "x.rs",
        new_path: "x.rs",
        old: None,
        new: Some("type T = u8;"),
    };
    let lists = changes(LANGUAGES, &[file], default_limit());
    let change = lists
        .first()
        .and_then(Option::as_ref)
        .and_then(|file| file.changes.first());
    assert_eq!(change.map(|change| change.status), Some(Status::Added));
}

#[test]
fn a_method_sharing_its_line_with_the_class_is_innermost() {
    let items = outline("x.ts", "class C { run() {} }", default_limit()).unwrap_or_default();
    assert_eq!(
        enclosing(&items, 1).map(|item| item.name.as_str()),
        Some("run")
    );
}
