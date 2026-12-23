//! `FleetTree`: the projects and their agent threads. The library's tree owns the selection, the folds, the focus and
//! the scrolling; this owns the order of the rows, which holds still while the pointer is over them.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px, rgb,
};
use gpui_component::Icon;
use gpui_component::list::ListItem;
use gpui_component::tree::{TreeEntry, TreeItem, TreeState, tree};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{Theme, Token};

use crate::agent_status::AgentStatus;
use crate::fleet::{Project, Thread, age, held, sorted};
use crate::fonts::Typeset as _;
use crate::lucide::Lucide;
use crate::overlays::tooltip::Tooltip;

enum Row {
    Project {
        name: SharedString,
        needs_you: usize,
    },
    Thread(Thread),
}

/// Project and thread ids are separate, so each gets its own prefix in the tree.
fn project_key(id: &str) -> SharedString {
    format!("project:{id}").into()
}

fn thread_key(id: &str) -> SharedString {
    format!("thread:{id}").into()
}

/// The rows as the library takes them, folded as `folds` were. A project new to the tree starts expanded.
fn tree_items(projects: &[Project], folds: &[TreeItem]) -> Vec<TreeItem> {
    projects
        .iter()
        .map(|project| {
            let key = project_key(&project.id);
            let expanded = folds
                .iter()
                .find(|item| item.id == key)
                .is_none_or(TreeItem::is_expanded);
            TreeItem::new(key, project.name.clone())
                .folder(true)
                .expanded(expanded)
                .children(
                    project
                        .threads
                        .iter()
                        .map(|thread| TreeItem::new(thread_key(&thread.id), thread.title.clone())),
                )
        })
        .collect()
}

pub(crate) struct FleetTree {
    /// What was last given, in the caller's order.
    latest: Vec<Project>,
    /// What is drawn.
    shown: Vec<Project>,
    hovered: bool,
    state: Entity<TreeState>,
    /// The project items given to the tree, which share their folds with it.
    folds: Vec<TreeItem>,
    rows: Rc<HashMap<SharedString, Row>>,
    pub(crate) theme: Theme,
}

impl FleetTree {
    pub(crate) fn new(projects: Vec<Project>, theme: &Theme, cx: &mut Context<'_, Self>) -> Self {
        let mut this = Self {
            latest: projects.clone(),
            shown: Vec::new(),
            hovered: false,
            state: cx.new(|cx| TreeState::new(cx)),
            folds: Vec::new(),
            rows: Rc::default(),
            theme: theme.clone(),
        };
        this.show(sorted(projects), cx);
        this
    }

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "for the screens that compose the tree")
    )]
    pub(crate) fn update(&mut self, projects: Vec<Project>, cx: &mut Context<'_, Self>) {
        self.latest.clone_from(&projects);
        let next = if self.hovered {
            held(&self.shown, projects)
        } else {
            sorted(projects)
        };
        self.show(next, cx);
    }

    fn hover(&mut self, hovered: bool, cx: &mut Context<'_, Self>) {
        self.hovered = hovered;
        if !hovered {
            let next = sorted(self.latest.clone());
            if next != self.shown {
                self.show(next, cx);
            }
        }
    }

    pub(crate) fn select(&self, thread: &str, cx: &mut Context<'_, Self>) {
        let key = thread_key(thread);
        self.state.update(cx, |state, cx| {
            if let Some(index) = state.index_of(&key) {
                state.set_selected_index(Some(index), cx);
            }
        });
    }

    /// Collapses a project.
    pub(crate) fn fold(&mut self, project: &str, cx: &mut Context<'_, Self>) {
        let key = project_key(project);
        for item in &mut self.folds {
            if item.id == key {
                *item = item.clone().expanded(false);
            }
        }
        let items = tree_items(&self.shown, &self.folds);
        self.set_items(items, cx);
    }

    fn set_items(&mut self, items: Vec<TreeItem>, cx: &mut Context<'_, Self>) {
        self.folds.clone_from(&items);
        self.state.update(cx, |state, cx| {
            let selected = state.selected_item().map(|item| item.id.clone());
            state.set_items(items, cx);
            let index = selected.and_then(|id| state.index_of(&id));
            state.set_selected_index(index, cx);
        });
        cx.notify();
    }

    fn show(&mut self, projects: Vec<Project>, cx: &mut Context<'_, Self>) {
        let mut rows = HashMap::new();
        for project in &projects {
            rows.insert(
                project_key(&project.id),
                Row::Project {
                    name: project.name.clone(),
                    needs_you: project.needs_you(),
                },
            );
            for thread in &project.threads {
                rows.insert(thread_key(&thread.id), Row::Thread(thread.clone()));
            }
        }
        self.rows = Rc::new(rows);
        let items = tree_items(&projects, &self.folds);
        self.shown = projects;
        self.set_items(items, cx);
    }
}

fn row(
    index: usize,
    content: Option<&Row>,
    entry: &TreeEntry,
    selected: bool,
    theme: &Theme,
) -> ListItem {
    let colour = |token| rgb(theme.color(token).hex());
    let ink = if selected {
        Token::InkBright
    } else {
        Token::Ink
    };
    // The library's selection fill is a faint wash, so the line paints its own over the whole row.
    let line = div()
        .flex()
        .items_center()
        .gap(px(f32::from(space::S6)))
        .h(px(f32::from(size::ROW)))
        .pr(px(f32::from(space::S8)))
        .when(selected, |line| line.bg(colour(Token::Selected)))
        .text_color(colour(ink));
    let name = |name: &SharedString| div().flex_1().min_w_0().truncate().child(name.clone());
    let item = ListItem::new(index).h(px(f32::from(size::ROW))).p_0();
    match content {
        Some(Row::Project {
            name: title,
            needs_you,
        }) => {
            let chevron = if entry.is_expanded() {
                Lucide::ChevronDown
            } else {
                Lucide::ChevronRight
            };
            let icon = |icon: Lucide| {
                Icon::new(icon)
                    .size(px(f32::from(size::ICON)))
                    .text_color(colour(Token::InkMuted))
            };
            let count = (*needs_you > 0).then(|| {
                div()
                    .typeset(text::READOUT)
                    .text_color(colour(Token::StatusAttention))
                    .child(needs_you.to_string())
            });
            item.child(
                line.pl(px(f32::from(space::S8)))
                    .typeset(text::LABEL_STRONG)
                    .child(icon(chevron))
                    .child(icon(Lucide::FolderGit2))
                    .child(name(title))
                    .children(count),
            )
        }
        Some(Row::Thread(thread)) => {
            let last = thread.idle_secs.map(|secs| {
                div()
                    .typeset(text::CAPTION)
                    .text_color(colour(Token::InkMuted))
                    .child(age(secs))
            });
            item.accessibility_label(format!("{}, {}", thread.title, thread.state.word()))
                .child(
                    line.pl(px(f32::from(space::S8 + size::TREE_INDENT)))
                        .typeset(text::LABEL)
                        .child(Tooltip::new(
                            ("fleet-glyph", index),
                            thread.state.word(),
                            AgentStatus::new(thread.state, theme).glyph_only(),
                            theme,
                        ))
                        .child(name(&thread.title))
                        .children(last),
                )
        }
        None => item,
    }
}

impl Render for FleetTree {
    fn render(&mut self, _: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let rows = Rc::clone(&self.rows);
        let theme = self.theme.clone();
        div()
            .id("fleet-tree")
            .size_full()
            .bg(rgb(self.theme.color(Token::Deck).hex()))
            .on_hover(cx.listener(|this, hovered, _, cx| this.hover(*hovered, cx)))
            .child(tree(&self.state, move |index, entry, selected, _, _| {
                let content = rows.get(&entry.item().id);
                row(index, content, entry, selected, &theme)
            }))
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::agent_status::AgentState;

    fn fleet(second: AgentState) -> Vec<Project> {
        let thread = |id: &'static str, state| Thread {
            id: id.into(),
            title: id.into(),
            state,
            idle_secs: None,
        };
        vec![Project {
            id: "p".into(),
            name: "p".into(),
            threads: vec![thread("a", AgentState::Running), thread("b", second)],
        }]
    }

    fn selected(tree: &Entity<FleetTree>, cx: &TestAppContext) -> Option<SharedString> {
        tree.read_with(cx, |tree, cx| {
            let item = tree.state.read(cx).selected_item();
            item.map(|item| item.id.clone())
        })
    }

    #[gpui::test]
    fn the_selected_thread_stays_selected_when_an_update_moves_it(cx: &mut TestAppContext) {
        let tree = cx.new(|cx| FleetTree::new(fleet(AgentState::Idle), &Theme::darcula(), cx));

        tree.update(cx, |tree, cx| {
            tree.select("b", cx);
            tree.update(fleet(AgentState::NeedsYou), cx);
        });

        assert_eq!(selected(&tree, cx), Some("thread:b".into()));
    }

    #[gpui::test]
    fn selecting_a_folded_thread_keeps_the_selection(cx: &mut TestAppContext) {
        let mut projects = fleet(AgentState::Idle);
        projects.push(Project {
            id: "q".into(),
            name: "q".into(),
            threads: vec![Thread {
                id: "c".into(),
                title: "c".into(),
                state: AgentState::Idle,
                idle_secs: None,
            }],
        });
        let tree = cx.new(|cx| FleetTree::new(projects, &Theme::darcula(), cx));

        tree.update(cx, |tree, cx| {
            tree.select("a", cx);
            tree.fold("q", cx);
            tree.select("c", cx);
        });

        assert_eq!(selected(&tree, cx), Some("thread:a".into()));
    }

    fn project(id: &'static str) -> Project {
        Project {
            id: id.into(),
            name: id.into(),
            threads: Vec::new(),
        }
    }

    #[test]
    fn a_collapsed_project_stays_collapsed_when_the_rows_are_rebuilt() {
        let folds = [TreeItem::new(project_key("q"), "q").expanded(false)];

        let items = tree_items(&[project("new"), project("q")], &folds);

        let expanded: Vec<bool> = items.iter().map(TreeItem::is_expanded).collect();
        assert_eq!(expanded, [true, false]);
    }
}
