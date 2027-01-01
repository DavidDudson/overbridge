//! Write a GitHub Projects v2 `Status`, adding the issue to the board when it is not on it.

use serde_json::Value;

use super::write::said;
use super::{Provider, Refusal};

const READ: &str = "query($owner:String!,$name:String!,$number:Int!,$board:String!,$boardNumber:Int!){repository(owner:$owner,name:$name){issue(number:$number){id projectItems(first:20){nodes{id project{id}}}}} repositoryOwner(login:$board){... on ProjectV2Owner{projectV2(number:$boardNumber){id field(name:\"Status\"){... on ProjectV2SingleSelectField{id options{id name}}}}}}}";
const ADD: &str = "mutation($project:ID!,$content:ID!){addProjectV2ItemById(input:{projectId:$project,contentId:$content}){item{id}}}";
const SET: &str = "mutation($project:ID!,$item:ID!,$field:ID!,$option:String!){updateProjectV2ItemFieldValue(input:{projectId:$project,itemId:$item,fieldId:$field,value:{singleSelectOptionId:$option}}){projectV2Item{id}}}";

fn text<'doc>(doc: &'doc Value, path: &str) -> Option<&'doc str> {
    doc.pointer(path).and_then(Value::as_str)
}

fn graphql(
    provider: &Provider<'_>,
    query: &str,
    fields: &[(&str, &str)],
) -> Result<Value, Refusal> {
    let query = format!("query={query}");
    let args: Vec<&str> = ["api", "graphql", "-f", &query]
        .into_iter()
        .chain(fields.iter().flat_map(|(flag, field)| [*flag, *field]))
        .collect();
    let ran = provider.cli.run("gh", &args);

    serde_json::from_str(&ran.stdout)
        .ok()
        .filter(|_| ran.ok)
        .ok_or_else(|| Refusal(format!("github: the board call failed: {}", said(&ran))))
}

/// Set the Status of issue `id` on `board` (`owner/number`) to the option named `status`.
///
/// # Errors
/// The board, the item or the option could not be read, or the write failed.
pub fn set_status(
    provider: &Provider<'_>,
    id: &str,
    board: &str,
    status: &str,
) -> Result<(), Refusal> {
    let number = provider.normalize(id);
    let repo = provider.repo()?;
    let (Some((owner, name)), Some((login, board_number))) =
        (repo.split_once('/'), board.split_once('/'))
    else {
        return Err(Refusal(format!(
            "github: '{board}' is not <owner>/<number>"
        )));
    };
    let read = graphql(
        provider,
        READ,
        &[
            ("-f", &format!("owner={owner}")),
            ("-f", &format!("name={name}")),
            ("-F", &format!("number={number}")),
            ("-f", &format!("board={login}")),
            ("-F", &format!("boardNumber={board_number}")),
        ],
    )?;
    let project = text(&read, "/data/repositoryOwner/projectV2/id")
        .ok_or_else(|| Refusal(format!("github: no project {board}")))?;
    let field = text(&read, "/data/repositoryOwner/projectV2/field/id")
        .ok_or_else(|| Refusal(format!("github: project {board} has no Status field")))?;
    let option = read
        .pointer("/data/repositoryOwner/projectV2/field/options")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|option| {
            text(option, "/name").is_some_and(|found| found.eq_ignore_ascii_case(status))
        })
        .and_then(|option| text(option, "/id"))
        .ok_or_else(|| Refusal(format!("github: project {board} has no Status '{status}'")))?;
    let held = read
        .pointer("/data/repository/issue/projectItems/nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|item| text(item, "/project/id") == Some(project))
        .and_then(|item| text(item, "/id"));
    let added;
    let item = if let Some(item) = held {
        item
    } else {
        let content = text(&read, "/data/repository/issue/id")
            .ok_or_else(|| Refusal(format!("github: no issue #{number}")))?;
        added = graphql(
            provider,
            ADD,
            &[
                ("-f", &format!("project={project}")),
                ("-f", &format!("content={content}")),
            ],
        )?;
        text(&added, "/data/addProjectV2ItemById/item/id")
            .ok_or_else(|| Refusal(format!("github: could not add #{number} to {board}")))?
    };

    graphql(
        provider,
        SET,
        &[
            ("-f", &format!("project={project}")),
            ("-f", &format!("item={item}")),
            ("-f", &format!("field={field}")),
            ("-f", &format!("option={option}")),
        ],
    )
    .map(|_| ())
}
