#[test]
fn obd_does_not_depend_on_the_chat_pane_crate() {
    assert!(!include_str!("../Cargo.toml").contains("ob-gui-chat"));
}
