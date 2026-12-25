//! `armada` through `create`, `tick` and `status`, over a fixture root and fake `gh`. The child `start` is a
//! stand-in that logs its call and records the claim.

mod common;
mod exe;
mod tmux;

use common::{Ran, Res, World, drive, world};
use pretty_assertions::assert_eq;
use tmux::{Server, args};

fn run(world: &World, server: &Server, words: &[&str]) -> Res<Ran> {
    let root = world.root.to_string_lossy().into_owned();
    let own = format!("{root}/fake-ob");
    let path = format!("{root}/bin:{}", std::env::var("PATH").unwrap_or_default());
    let mut all = vec!["armada"];
    all.extend_from_slice(words);

    drive(
        world,
        None,
        &args(&all),
        &server.client("ob"),
        &[("OVERBRIDGE_SELF", own.as_str()), ("PATH", path.as_str())],
    )
}

/// What `start` was asked, one call a line.
fn started(world: &World) -> String {
    std::fs::read_to_string(world.root.join("starts.log")).unwrap_or_default()
}

/// Make `gh` answer the armada's one read with `repository`.
fn github(world: &World, repository: &str) -> Res<()> {
    let reply = world.root.join("reply.json");

    std::fs::write(
        &reply,
        format!(r#"{{"data":{{"repository":{repository}}}}}"#),
    )?;
    exe::write(
        &world.root.join("bin/gh"),
        format!("#!/bin/sh\nexec cat '{}'\n", reply.display()),
    )?;

    Ok(())
}

fn fixture() -> Res<World> {
    let world = world("start")?;
    let root = world.root.to_string_lossy().into_owned();

    std::fs::write(
        world.root.join("repos.toml"),
        "[repos.app]\nurl = \"git@github.com:o/r.git\"\n",
    )?;
    exe::write(
        &world.root.join("fake-ob"),
        format!(
            r#"#!/bin/sh
echo "$2 $3" >> '{root}/starts.log'
jq --arg ws "w-$3" --arg branch "$3-work" '.workspaces[$ws] = {{repos: {{app: {{branch: $branch}}}}}}' \
  '{root}/.overbridge/state.json' > '{root}/.overbridge/state.tmp'
mv '{root}/.overbridge/state.tmp' '{root}/.overbridge/state.json'
echo "w-$3"
"#
        ),
    )?;
    github(&world, "{}")?;
    std::fs::write(
        world.root.join("list.json"),
        r#"{"repo":"app","items":[{"id":5},{"id":6,"after":[5]}]}"#,
    )?;

    Ok(world)
}

#[test]
fn a_dependent_starts_only_once_its_blocker_merged() -> Res<()> {
    let server = Server::start("armada");
    let world = fixture()?;
    let list = world.root.join("list.json").to_string_lossy().into_owned();

    let made = run(&world, &server, &["create", "epic", "--file", &list])?;
    assert_eq!(
        (made.code, made.out.contains("epic")),
        (0, true),
        "{}",
        made.err
    );

    for _ in 0..2 {
        let ran = run(&world, &server, &["tick", "epic"])?;
        assert_eq!(ran.code, 0, "{}", ran.err);
    }
    assert_eq!(started(&world), "app 5\n");

    github(
        &world,
        r#"{"b0":{"nodes":[{"number":9,"state":"MERGED","headRefOid":"abc","isCrossRepository":false}]}}"#,
    )?;
    let ran = run(&world, &server, &["tick", "epic"])?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(started(&world), "app 5\napp 6\n");

    Ok(())
}
