use super::{
    Input, Problem, frontmatter, get, last_segment, prose_lines, re, resolves, skill_dir_of,
};

const MAX_DESCRIPTION: usize = 500;

const PLUGINS: [(&str, &str); 2] = [
    ("overbridge", "skills/workspace/SKILL.md"),
    ("overbridge-review", "skills/mob-review/panel.md"),
];

fn head_problems(file: &str, text: &str) -> Vec<Problem> {
    let Some(dir) = skill_dir_of(file).filter(|dir| *file == format!("{dir}/SKILL.md")) else {
        return Vec::new();
    };
    let front = frontmatter(text);
    let folder = last_segment(&dir);
    let mut out = Vec::new();

    if front.is_empty() {
        return out;
    }

    match get(&front, "name") {
        Some(name) if name == folder => {}
        found => out.push(Problem::at(
            file,
            2,
            format!("name must be {folder}, found {}", found.unwrap_or("none")),
        )),
    }
    let length = get(&front, "description").map_or(0, |value| value.chars().count());

    if length > MAX_DESCRIPTION {
        out.push(Problem::at(
            file,
            1,
            format!("description is {length} characters, the cap is {MAX_DESCRIPTION}"),
        ));
    }

    out
}

fn path_problems(input: &Input<'_>, file: &str, text: &str) -> Vec<Problem> {
    let path = re(r"`((?:\.\./|\./|references/)[A-Za-z0-9_./-]+\.[a-z]+)`");
    let mut out = Vec::new();

    for (number, line) in prose_lines(text) {
        for found in path.all(line) {
            let target = found.get(1).map_or("", |name| name.as_str());
            let in_skill =
                skill_dir_of(file).is_some_and(|dir| input.files.has(&format!("{dir}/{target}")));

            if !in_skill && !resolves(input, file, target) {
                out.push(Problem::at(
                    file,
                    number,
                    format!("path {target} does not exist"),
                ));
            }
        }
    }

    out
}

fn name_problems(input: &Input<'_>, file: &str, text: &str) -> Vec<Problem> {
    let mention = re(r"\b(overbridge(?:-review)?):([a-z][a-z0-9-]*)");
    let mut out = Vec::new();

    for (idx, line) in text.split('\n').enumerate() {
        for found in mention.all(line) {
            let (Some(plugin), Some(skill)) = (found.get(1), found.get(2)) else {
                continue;
            };
            let marker = PLUGINS
                .iter()
                .find(|(name, _)| *name == plugin.as_str())
                .map_or("", |(_, marker)| marker);
            let Some(root) = input
                .files
                .iter()
                .find_map(|(path, _)| path.strip_suffix(marker))
            else {
                continue;
            };

            if !input
                .files
                .has(&format!("{root}skills/{}/SKILL.md", skill.as_str()))
            {
                out.push(Problem::at(
                    file,
                    idx.saturating_add(1),
                    format!("{}:{} is not a skill", plugin.as_str(), skill.as_str()),
                ));
            }
        }
    }

    out
}

pub(super) fn problems(input: &Input<'_>, file: &str, text: &str) -> Vec<Problem> {
    let mut out = head_problems(file, text);

    out.extend(path_problems(input, file, text));
    out.extend(name_problems(input, file, text));

    out
}
