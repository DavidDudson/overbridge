use ob_propose::{Kind, NewProposal, UpdateError, add, read_batch, update_batch};
use pretty_assertions::assert_eq;

fn item() -> NewProposal {
    NewProposal {
        dir: "/r".to_owned(),
        file: "a.md".to_owned(),
        kind: Kind::Docs,
        why: "w".to_owned(),
        diff: "d".to_owned(),
        applied: false,
    }
}

#[test]
fn an_update_is_stored_and_read_back() {
    let meta = tempfile::tempdir().expect("tempdir");
    let next = update_batch::<String>(meta.path(), "ws", |batch| Ok(add(&batch, vec![item()]).0))
        .expect("update");
    let stored = read_batch(meta.path(), "ws");

    assert_eq!(stored, next);
    assert_eq!(stored.proposals.len(), 1);
    assert_eq!(stored.next_id, 2);
}

#[test]
fn the_outcome_record_keeps_a_withdrawn_proposal_without_its_diff() {
    let root = tempfile::tempdir().expect("tempdir");
    let meta = root.path().join(".overbridge");
    let proposal = NewProposal {
        dir: root.path().join("ws/app").display().to_string(),
        diff: "secret-diff".to_owned(),
        ..item()
    };

    update_batch::<String>(&meta, "ws", |batch| Ok(add(&batch, vec![proposal]).0)).expect("add");
    update_batch::<String>(&meta, "ws", |mut batch| {
        batch.proposals.clear();

        Ok(batch)
    })
    .expect("withdraw");

    let text = std::fs::read_to_string(meta.join("outcomes/ws.json")).expect("record");
    let outcome = ob_fs::outcome::read(&meta, "ws")
        .expect("read")
        .expect("record");
    let held: Vec<_> = outcome.layers["app@"]
        .proposals
        .iter()
        .flatten()
        .map(|one| (one.file.as_str(), one.why.as_str(), one.decision.as_str()))
        .collect();

    assert_eq!(held, [("a.md", "w", "withdrawn")]);
    assert!(!text.contains("secret-diff"));
}

#[test]
fn a_refused_change_writes_nothing_and_frees_the_lock() {
    let meta = tempfile::tempdir().expect("tempdir");
    let refused = update_batch(meta.path(), "ws", |_| Err("no".to_owned()));

    assert!(matches!(&refused, Err(UpdateError::Refused(why)) if why == "no"));
    assert_eq!(read_batch(meta.path(), "ws").proposals, Vec::new());
    assert!(!meta.path().join("propose/ws.json.lock").exists());
    assert!(!meta.path().join("propose/ws.json").exists());
}

#[test]
fn a_stale_lock_file_is_broken_and_leaves_nothing_behind() {
    let meta = tempfile::tempdir().expect("tempdir");
    let lock = meta.path().join("propose/ws.json.lock");

    std::fs::create_dir_all(lock.parent().expect("parent")).expect("dir");
    std::fs::write(&lock, "").expect("lock");
    std::fs::File::options()
        .write(true)
        .open(&lock)
        .expect("open")
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60))
        .expect("age");

    update_batch::<String>(meta.path(), "ws", |batch| Ok(add(&batch, vec![item()]).0))
        .expect("update");

    let names: Vec<String> = std::fs::read_dir(meta.path().join("propose"))
        .expect("read")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();

    assert_eq!(names, vec!["ws.json".to_owned()]);
    assert!(!lock.exists());
}

#[test]
fn a_damaged_file_or_a_bad_proposal_reads_as_less() {
    let meta = tempfile::tempdir().expect("tempdir");
    let dir = meta.path().join("propose");

    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(dir.join("ws.json"), "{not json").expect("write");
    assert_eq!(read_batch(meta.path(), "ws").proposals, Vec::new());

    let good = r#"{"dir":"/r","file":"a.md","kind":"docs","why":"w","diff":"d","applied":false,"id":1,"status":"pending","rev":0}"#;
    let bad = r#"{"dir":"/r","file":"b.md","kind":"nonsense","why":"w","diff":"d","id":2,"status":"pending","rev":0}"#;

    std::fs::write(
        dir.join("ws.json"),
        format!(r#"{{"v":1,"nextId":3,"proposals":[{good},{bad}],"waiter":7}}"#),
    )
    .expect("write");

    let read = read_batch(meta.path(), "ws");

    assert_eq!(read.proposals.len(), 1);
    assert_eq!((read.next_id, read.waiter), (3, Some(7)));
}
