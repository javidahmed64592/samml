//! Editing where a mod's files go, with plain choices (see `rules`), and a
//! picker that browses for the item a rule places: the mod's folder for a
//! mod in the library, or the chosen files for a mod being added
//! ([`Browse`]). [`RuleList`] is the list of custom rules, shared by the
//! editor for a mod in the library and the form that adds a mod.
//!
//! The three choices are cards with a line each, and one "?" by their
//! heading says what each means.
//!
//! Custom rules that aren't filled in are not saved: Save points at each
//! one and says what is missing, so an empty rule never stands for "the
//! whole mod".

use crate::api;
use crate::icons::{Icon, icon};
use crate::rules::{Deployment, Part, Place, RuleForm};
use crate::widgets::{Hint, LeftOutList};
use leptos::prelude::*;
use leptos::task::spawn_local;
use samml_manifest::{FileEntry, FileRule, LeftOutItem, Placement};
use std::path::PathBuf;

/// Which of the three choices is selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The whole mod goes to `modloader/<name>`.
    Modloader,
    /// Everything goes straight into the game folder.
    GameFolder,
    /// Custom rules.
    Custom,
}

/// One of a few choices, as a card with a radio button, its label and a
/// line under it. `group` names the radio group.
pub fn option_card<T>(
    chosen: RwSignal<T>,
    value: T,
    group: &'static str,
    label: &'static str,
    help: impl IntoView + 'static,
) -> impl IntoView
where
    T: Copy + PartialEq + Send + Sync + 'static,
{
    view! {
        <label class="option" class:chosen={move || chosen.get() == value}>
            <input
                type="radio"
                name=group
                prop:checked=move || chosen.get() == value
                on:change=move |_| chosen.set(value)
            />
            <span class="option-text">
                <span class="option-label">{label}</span>
                <span class="option-help">{help}</span>
            </span>
        </label>
    }
}

/// One of the three choices of where a mod goes.
pub fn choice(
    kind: RwSignal<Kind>,
    value: Kind,
    label: &'static str,
    help: impl IntoView + 'static,
) -> impl IntoView {
    option_card(kind, value, "deployment", label, help)
}

/// The line under modloader, for the mod `name`.
pub fn modloader_help(name: &str) -> String {
    format!("Most mods. Into modloader/{name}.")
}

/// The line under the game folder.
pub const GAME_FOLDER_HELP: &str = "CLEO, ASI loaders. Straight into the game folder.";

/// The line under custom rules.
pub const CUSTOM_HELP: &str = "Choose where each part goes.";

/// What each of the three choices means, by their heading, one per line.
pub const DEPLOYMENT_HELP: &str = "Modloader: the whole mod goes to modloader/<its name>. Right for most mods made for Modloader.\nGame folder: everything in the mod goes straight into the game folder, as CLEO or an ASI loader needs. Game files it replaces are kept and put back when the game closes.\nCustom: you choose where each part of the mod goes. Anything not listed stays out of the game.";

/// What the rule picker browses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Browse {
    /// The folder of the mod with this id, in the library.
    Mod(String),
    /// The files chosen for a mod being added, as importing them with this
    /// placement will lay them out.
    Sources(Vec<PathBuf>, Placement),
}

impl Browse {
    async fn list(self, relative: String) -> Result<Vec<FileEntry>, String> {
        match self {
            Browse::Mod(id) => api::list_mod_files(&id, &relative).await,
            Browse::Sources(sources, placement) => {
                api::list_source_files(&sources, placement, &relative).await
            }
        }
    }

    /// What `rules` leave out of the mod, or `None` if there are no files
    /// to check yet.
    async fn left_out(self, rules: Vec<FileRule>) -> Option<Vec<LeftOutItem>> {
        match self {
            Browse::Mod(id) => api::left_out_of_mod(&id, Some(&rules)).await.ok(),
            Browse::Sources(sources, _) if sources.is_empty() => None,
            Browse::Sources(sources, placement) => {
                api::left_out_of_sources(&sources, placement, Some(&rules))
                    .await
                    .ok()
            }
        }
    }
}

/// One custom rule being edited, with a key so editing it doesn't rebuild
/// the other rows.
#[derive(Clone, Copy)]
struct Row {
    key: usize,
    form: RwSignal<RuleForm>,
}

/// The custom rules being edited.
#[derive(Clone, Copy)]
pub struct RuleRows {
    rows: RwSignal<Vec<Row>>,
    next_key: StoredValue<usize>,
}

impl RuleRows {
    /// Rows for `forms`.
    pub fn new(forms: Vec<RuleForm>) -> Self {
        let rows = RuleRows {
            rows: RwSignal::new(Vec::new()),
            next_key: StoredValue::new(0),
        };
        for form in forms {
            rows.push(form);
        }
        rows
    }

    fn push(&self, form: RuleForm) {
        let key = self.next_key.get_value();
        self.next_key.set_value(key + 1);
        self.rows.update(|rows| {
            rows.push(Row {
                key,
                form: RwSignal::new(form),
            })
        });
    }

    /// The rules as they are now. Tracks every row.
    pub fn forms(&self) -> Vec<RuleForm> {
        self.rows
            .with(|rows| rows.iter().map(|row| row.form.get()).collect())
    }

    /// The rules as they are now, without tracking.
    pub fn forms_untracked(&self) -> Vec<RuleForm> {
        self.rows
            .with_untracked(|rows| rows.iter().map(|row| row.form.get_untracked()).collect())
    }

    /// True if any rule isn't filled in, or places an item in `missing`.
    /// Tracks every row.
    pub fn unfinished(&self, missing: &[String]) -> bool {
        self.forms()
            .iter()
            .any(|form| row_problem(form, missing).is_some())
    }
}

/// Why the rule `form` can't be saved, if it can't: something isn't filled
/// in, or its item is one of `missing`.
fn row_problem(form: &RuleForm, missing: &[String]) -> Option<String> {
    if let Some(problem) = form.problem() {
        return Some(problem.to_string());
    }
    form.item()
        .filter(|item| missing.iter().any(|m| m == item))
        .map(missing_text)
}

/// Why a rule whose item isn't among the chosen files can't be saved.
fn missing_text(item: &str) -> String {
    format!(
        "\u{201c}{item}\u{201d} isn't among the chosen files. Choose another item, or remove the rule."
    )
}

/// The list of custom rules, with a button to add one. `browse` is what
/// each rule's picker looks in. With `show_problems`, each unfinished rule
/// says why; `missing` holds the items not among the chosen files.
/// `empty_note` is shown when there are no rules. Under the rules, what
/// the finished ones leave out of the game, kept up to date as they change.
#[component]
pub fn RuleList(
    rows: RuleRows,
    #[prop(into)] browse: Signal<Browse>,
    show_problems: RwSignal<bool>,
    #[prop(into)] missing: Signal<Vec<String>>,
    empty_note: &'static str,
) -> impl IntoView {
    // `None` until there are finished rules and files to check them on. An
    // answer that comes back after a newer question is dropped.
    let left_out = RwSignal::new(None::<Vec<LeftOutItem>>);
    let asked = StoredValue::new(0_u32);
    Effect::new(move |_| {
        let browse = browse.get();
        let rules: Vec<FileRule> = rows
            .forms()
            .iter()
            .filter(|form| form.problem().is_none())
            .map(RuleForm::to_rule)
            .collect();
        asked.update_value(|n| *n += 1);
        let this = asked.get_value();
        if rules.is_empty() {
            left_out.set(None);
            return;
        }
        spawn_local(async move {
            let answer = browse.left_out(rules).await;
            if asked.try_get_value() == Some(this) {
                left_out.try_set(answer);
            }
        });
    });
    let items = Signal::derive(move || left_out.get().unwrap_or_default());

    view! {
        <ul class="rules">
            <For each=move || rows.rows.get() key=|row| row.key let:row>
                <RuleRow
                    browse
                    form=row.form
                    show_problem=show_problems
                    missing
                    on_remove=Callback::new(move |()| {
                        rows.rows.update(|rows| rows.retain(|r| r.key != row.key))
                    })
                />
            </For>
        </ul>
        {move || {
            rows.rows.with(Vec::is_empty).then(|| view! { <p class="muted">{empty_note}</p> })
        }}
        <button class="add-rule" type="button" on:click=move |_| rows.push(RuleForm::new())>
            {icon(Icon::Plus, 16)}
            <span>"Add a rule"</span>
        </button>
        <Show when=move || left_out.with(|l| l.as_ref().is_some_and(|l| !l.is_empty()))>
            <LeftOutList items />
        </Show>
        <Show when=move || left_out.with(|l| l.as_ref().is_some_and(Vec::is_empty))>
            <p class="muted left-out">"Everything in the mod goes into the game."</p>
        </Show>
    }
}

/// The editor for the rules of the mod `mod_id`, in the library. `on_save`
/// gets the rules to save.
#[component]
pub fn RuleEditor(
    mod_id: String,
    mod_name: String,
    files: Option<Vec<FileRule>>,
    on_save: Callback<Option<Vec<FileRule>>>,
    on_cancel: Callback<()>,
) -> impl IntoView {
    let deployment = Deployment::from_files(files.as_deref());
    let kind = RwSignal::new(match deployment {
        Deployment::Modloader => Kind::Modloader,
        Deployment::GameFolder => Kind::GameFolder,
        Deployment::Custom(_) => Kind::Custom,
    });
    let rows = RuleRows::new(match deployment {
        Deployment::Custom(forms) => forms,
        _ => Vec::new(),
    });
    // Set by a Save that found unfinished rules; each one then says why.
    let tried = RwSignal::new(false);
    let unfinished = move || kind.get() == Kind::Custom && rows.unfinished(&[]);

    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if untrack(unfinished) {
            tried.set(true);
            return;
        }
        let deployment = match kind.get_untracked() {
            Kind::Modloader => Deployment::Modloader,
            Kind::GameFolder => Deployment::GameFolder,
            Kind::Custom => Deployment::Custom(rows.forms_untracked()),
        };
        on_save.run(deployment.to_files());
    };
    view! {
        <form class="rule-editor" on:submit=save>
            <span class="label">"Where it goes" <Hint text=DEPLOYMENT_HELP /></span>
            <div class="options">
                {choice(kind, Kind::Modloader, "Modloader", modloader_help(&mod_name))}
                {choice(kind, Kind::GameFolder, "Game folder", GAME_FOLDER_HELP)}
                {choice(kind, Kind::Custom, "Custom", CUSTOM_HELP)}
            </div>
            <Show when=move || kind.get() == Kind::Custom>
                <RuleList
                    rows
                    browse=Signal::stored(Browse::Mod(mod_id.clone()))
                    show_problems=tried
                    missing=Signal::stored(Vec::new())
                    empty_note="No rules yet: with none, the mod goes to modloader."
                />
            </Show>
            {move || {
                (tried.get() && unfinished())
                    .then(|| {
                        view! { <p class="error">"Finish or remove the rules marked above, then save."</p> }
                    })
            }}
            <span class="actions">
                <button type="submit">"Save"</button>
                <button type="button" on:click=move |_| on_cancel.run(())>
                    "Cancel"
                </button>
            </span>
        </form>
    }
}

/// One custom rule: what to place, and where. With `show_problem`, says
/// why it can't be saved, if it can't.
#[component]
fn RuleRow(
    browse: Signal<Browse>,
    form: RwSignal<RuleForm>,
    show_problem: RwSignal<bool>,
    missing: Signal<Vec<String>>,
    on_remove: Callback<()>,
) -> impl IntoView {
    let picking = RwSignal::new(false);
    let place_kind = move || match form.with(|f| f.place.clone()) {
        Place::GameFolder => "game",
        Place::Inside(_) => "inside",
        Place::At(_) => "at",
    };
    let place_path = move || match form.with(|f| f.place.clone()) {
        Place::GameFolder => String::new(),
        Place::Inside(path) | Place::At(path) => path,
    };
    let set_place_kind = move |value: String| {
        form.update(|f| {
            let path = match &f.place {
                Place::GameFolder => String::new(),
                Place::Inside(path) | Place::At(path) => path.clone(),
            };
            f.place = match value.as_str() {
                "inside" => Place::Inside(path),
                "at" => Place::At(path),
                _ => Place::GameFolder,
            };
        })
    };
    let set_place_path = move |path: String| {
        form.update(|f| match &mut f.place {
            Place::Inside(p) | Place::At(p) => *p = path,
            Place::GameFolder => {}
        })
    };
    let on_pick = Callback::new(move |(path, is_dir): (String, bool)| {
        form.update(|f| {
            f.source = path;
            if !is_dir && f.part == Part::Contents {
                f.part = Part::Item;
            }
        });
        picking.set(false);
    });
    let whole_mod = move || form.with(|f| f.part == Part::WholeMod);
    let problem = move || {
        show_problem
            .get()
            .then(|| missing.with(|missing| form.with(|f| row_problem(f, missing))))
            .flatten()
    };

    view! {
        <li class="rule" class:unfinished={move || problem().is_some()}>
            <div class="row">
                <span class="label">"Place"</span>
                <select
                    prop:value=move || match form.with(|f| f.part) {
                        Part::Item => "item",
                        Part::Contents => "contents",
                        Part::WholeMod => "whole",
                    }
                    on:change=move |event| {
                        let part = match event_target_value(&event).as_str() {
                            "contents" => Part::Contents,
                            "whole" => Part::WholeMod,
                            _ => Part::Item,
                        };
                        form.update(|f| f.part = part);
                        if part == Part::WholeMod {
                            picking.set(false);
                        }
                    }
                >
                    <option value="item">"the item"</option>
                    <option value="contents">"what's inside the folder"</option>
                    <option value="whole">"everything in the mod"</option>
                </select>
                <Show when=move || !whole_mod()>
                    <input
                        type="text"
                        spellcheck="false"
                        placeholder="a file or folder in the mod"
                        prop:value=move || form.with(|f| f.source.clone())
                        on:input=move |event| form.update(|f| f.source = event_target_value(&event))
                    />
                    <button type="button" on:click=move |_| picking.update(|p| *p = !*p)>
                        "Choose…"
                    </button>
                </Show>
            </div>
            <Show when=move || picking.get()>
                <FilePicker browse on_pick on_close=Callback::new(move |()| picking.set(false)) />
            </Show>
            <div class="row">
                <span class="label">"Put it"</span>
                <select prop:value=place_kind on:change=move |event| set_place_kind(event_target_value(&event))>
                    <option value="game">"in the game folder"</option>
                    <option value="inside">"inside this game folder:"</option>
                    <option value="at">"at this path in the game:"</option>
                </select>
                <Show when=move || place_kind() != "game">
                    <input
                        type="text"
                        spellcheck="false"
                        placeholder=move || {
                            if place_kind() == "inside" { "e.g. data" } else { "e.g. cleo/script.cs" }
                        }
                        prop:value=place_path
                        on:input=move |event| set_place_path(event_target_value(&event))
                    />
                </Show>
                <button
                    type="button"
                    class="icon-button"
                    aria-label="Remove this rule"
                    title="Remove this rule"
                    on:click=move |_| on_remove.run(())
                >
                    {icon(Icon::Trash, 16)}
                </button>
            </div>
            {move || problem().map(|problem| view! { <p class="error">{problem}</p> })}
        </li>
    }
}

/// Browses the mod, or the files chosen for it (`browse`), one folder at a
/// time. `on_pick` gets the chosen item's path inside the mod, and whether
/// it is a folder.
#[component]
fn FilePicker(
    browse: Signal<Browse>,
    on_pick: Callback<(String, bool)>,
    on_close: Callback<()>,
) -> impl IntoView {
    let folder = RwSignal::new(String::new());
    // The chosen files changed: the folder shown may not be there any more.
    Effect::new(move |previous: Option<Browse>| {
        let now = browse.get();
        if previous.is_some_and(|previous| previous != now)
            && !folder.with_untracked(String::is_empty)
        {
            folder.set(String::new());
        }
        now
    });
    let entries = LocalResource::new(move || browse.get().list(folder.get()));
    let join = move |name: &str| {
        let folder = folder.get_untracked();
        if folder.is_empty() {
            name.to_string()
        } else {
            format!("{folder}/{name}")
        }
    };

    view! {
        <div class="picker">
            <div class="row">
                <span class="path">
                    {move || {
                        let folder = folder.get();
                        if folder.is_empty() { "The mod's folder".to_string() } else { folder }
                    }}
                </span>
                <Show when=move || !folder.with(String::is_empty)>
                    <button
                        type="button"
                        class="icon-button"
                        aria-label="Up a folder"
                        title="Up a folder"
                        on:click=move |_| folder.update(|f| *f = parent(f))
                    >
                        {icon(Icon::Up, 16)}
                    </button>
                </Show>
                <button
                    type="button"
                    class="icon-button"
                    aria-label="Close"
                    title="Close"
                    on:click=move |_| on_close.run(())
                >
                    {icon(Icon::Cross, 16)}
                </button>
            </div>
            <Transition fallback=|| view! { <p class="muted">"Loading…"</p> }>
                {move || {
                    entries
                        .get()
                        .map(|result| match result {
                            Ok(list) if list.is_empty() => {
                                view! { <p class="muted">"This folder is empty."</p> }.into_any()
                            }
                            Ok(list) => {
                                view! {
                                    <ul class="entries">
                                        {list
                                            .into_iter()
                                            .map(|entry| {
                                                let name = entry.name.clone();
                                                let is_dir = entry.is_dir;
                                                let open = {
                                                    let name = name.clone();
                                                    move |_| {
                                                        let path = join(&name);
                                                        folder.set(path)
                                                    }
                                                };
                                                let pick = {
                                                    let name = name.clone();
                                                    move |_| on_pick.run((join(&name), is_dir))
                                                };
                                                view! {
                                                    <li>
                                                        {icon(if is_dir { Icon::Folder } else { Icon::File }, 16)}
                                                        {if is_dir {
                                                            view! {
                                                                <button type="button" class="link" on:click=open>
                                                                    {format!("{name}/")}
                                                                </button>
                                                            }
                                                                .into_any()
                                                        } else {
                                                            view! { <span>{name.clone()}</span> }.into_any()
                                                        }}
                                                        <button type="button" on:click=pick>
                                                            "Use"
                                                        </button>
                                                    </li>
                                                }
                                            })
                                            .collect_view()}
                                    </ul>
                                }
                                    .into_any()
                            }
                            Err(error) => view! { <p class="error">{error}</p> }.into_any(),
                        })
                }}
            </Transition>
        </div>
    }
}

/// The folder above `folder` inside the mod (`""` for its root).
fn parent(folder: &str) -> String {
    folder
        .rsplit_once('/')
        .map(|(parent, _)| parent.to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_is_blocked_by_what_is_missing_or_an_item_not_chosen() {
        let mut form = RuleForm::new();
        assert!(
            row_problem(&form, &[])
                .unwrap()
                .contains("Choose the file or folder")
        );
        form.source = "gone.asi".into();
        assert_eq!(row_problem(&form, &[]), None);
        let missing = ["gone.asi".to_string()];
        assert_eq!(
            row_problem(&form, &missing).as_deref(),
            Some(
                "\u{201c}gone.asi\u{201d} isn't among the chosen files. Choose another item, or remove the rule."
            )
        );
        form.part = Part::WholeMod;
        assert_eq!(row_problem(&form, &missing), None, "places no single item");
    }

    #[test]
    fn up_goes_one_folder_towards_the_mod_root() {
        assert_eq!(parent("data/maps/la"), "data/maps");
        assert_eq!(parent("data"), "");
        assert_eq!(parent(""), "");
    }
}
