//! Editing where a mod's files go, with plain choices (see `rules`), and a
//! picker that browses the mod's folder for the item a rule places.
//!
//! Custom rules that aren't filled in are not saved: Save points at each
//! one and says what is missing, so an empty rule never stands for "the
//! whole mod".

use crate::api;
use crate::rules::{Deployment, Part, Place, RuleForm};
use leptos::prelude::*;
use samml_manifest::FileRule;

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

/// One of the three choices, as a radio button with its explanation.
pub fn choice(
    kind: RwSignal<Kind>,
    value: Kind,
    label: &'static str,
    help: impl IntoView + 'static,
) -> impl IntoView {
    view! {
        <label class="choice">
            <input
                type="radio"
                name="deployment"
                prop:checked=move || kind.get() == value
                on:change=move |_| kind.set(value)
            />
            <span>
                <span class="label">{label}</span>
                <span class="help">{help}</span>
            </span>
        </label>
    }
}

/// What choosing modloader means for the mod `name`.
pub fn modloader_help(name: &str) -> String {
    format!("The whole mod goes to modloader/{name}. Right for most mods made for Modloader.")
}

/// What choosing the game folder means.
pub const GAME_FOLDER_HELP: &str = "Everything in the mod goes straight into the game folder, as CLEO or an ASI loader needs. Game files it replaces are kept and put back when the mod is removed.";

/// One custom rule being edited, with a key so editing it doesn't rebuild
/// the other rows.
#[derive(Clone, Copy)]
struct Row {
    key: usize,
    form: RwSignal<RuleForm>,
}

/// The editor for one mod's rules. `on_save` gets the rules to save. With
/// `custom`, a mod going to modloader starts on custom rules instead, with
/// one rule to fill in: for a mod just added with "Custom" chosen.
#[component]
pub fn RuleEditor(
    mod_id: String,
    mod_name: String,
    files: Option<Vec<FileRule>>,
    on_save: Callback<Option<Vec<FileRule>>>,
    on_cancel: Callback<()>,
    #[prop(optional)] custom: bool,
) -> impl IntoView {
    let deployment = match Deployment::from_files(files.as_deref()) {
        Deployment::Modloader if custom => Deployment::Custom(vec![RuleForm::new()]),
        deployment => deployment,
    };
    let kind = RwSignal::new(match deployment {
        Deployment::Modloader => Kind::Modloader,
        Deployment::GameFolder => Kind::GameFolder,
        Deployment::Custom(_) => Kind::Custom,
    });
    let next_key = StoredValue::new(0_usize);
    let new_row = move |form: RuleForm| {
        let key = next_key.get_value();
        next_key.set_value(key + 1);
        Row {
            key,
            form: RwSignal::new(form),
        }
    };
    let rows = RwSignal::new(match deployment {
        Deployment::Custom(forms) => forms.into_iter().map(new_row).collect(),
        _ => Vec::<Row>::new(),
    });
    let mod_id = StoredValue::new(mod_id);
    // Set by a Save that found unfinished rules; each one then says why.
    let tried = RwSignal::new(false);
    let unfinished = move || {
        kind.get() == Kind::Custom
            && rows.with(|rows| {
                rows.iter()
                    .any(|row| row.form.with(|f| f.problem().is_some()))
            })
    };
    // A mod just added may be far down the library.
    let form = NodeRef::<leptos::html::Form>::new();
    if custom {
        Effect::new(move |_| {
            if let Some(form) = form.get() {
                request_animation_frame(move || form.scroll_into_view());
            }
        });
    }

    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        if unfinished() {
            tried.set(true);
            return;
        }
        let deployment = match kind.get_untracked() {
            Kind::Modloader => Deployment::Modloader,
            Kind::GameFolder => Deployment::GameFolder,
            Kind::Custom => Deployment::Custom(
                rows.get_untracked()
                    .iter()
                    .map(|row| row.form.get_untracked())
                    .collect(),
            ),
        };
        on_save.run(deployment.to_files());
    };
    view! {
        <form class="rule-editor" node_ref=form on:submit=save>
            {choice(kind, Kind::Modloader, "Modloader (default)", modloader_help(&mod_name))}
            {choice(kind, Kind::GameFolder, "Game folder", GAME_FOLDER_HELP)}
            {choice(
                kind,
                Kind::Custom,
                "Custom",
                "Choose where each part of the mod goes. Anything not listed isn't deployed.",
            )}
            <Show when=move || kind.get() == Kind::Custom>
                <ul class="rules">
                    <For each=move || rows.get() key=|row| row.key let:row>
                        <RuleRow
                            mod_id=mod_id.get_value()
                            form=row.form
                            show_problem=tried
                            on_remove=Callback::new(move |()| {
                                rows.update(|rows| rows.retain(|r| r.key != row.key))
                            })
                        />
                    </For>
                </ul>
                {move || {
                    rows.with(Vec::is_empty)
                        .then(|| {
                            view! {
                                <p class="muted">"No rules yet: with none, the mod goes to modloader."</p>
                            }
                        })
                }}
                <button
                    type="button"
                    on:click=move |_| rows.update(|rows| rows.push(new_row(RuleForm::new())))
                >
                    "Add a rule"
                </button>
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
/// what is missing if it isn't filled in.
#[component]
fn RuleRow(
    mod_id: String,
    form: RwSignal<RuleForm>,
    show_problem: RwSignal<bool>,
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
            .then(|| form.with(RuleForm::problem))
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
                <FilePicker mod_id=mod_id.clone() on_pick on_close=Callback::new(move |()| picking.set(false)) />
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
                <button type="button" class="danger-text" on:click=move |_| on_remove.run(())>
                    "Remove"
                </button>
            </div>
            {move || problem().map(|problem| view! { <p class="error">{problem}</p> })}
        </li>
    }
}

/// Browses the mod's folder one level at a time. `on_pick` gets the chosen
/// item's path inside the mod, and whether it is a folder.
#[component]
fn FilePicker(
    mod_id: String,
    on_pick: Callback<(String, bool)>,
    on_close: Callback<()>,
) -> impl IntoView {
    let folder = RwSignal::new(String::new());
    let mod_id = StoredValue::new(mod_id);
    let entries = LocalResource::new(move || {
        let folder = folder.get();
        let id = mod_id.get_value();
        async move { api::list_mod_files(&id, &folder).await }
    });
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
                    <button type="button" on:click=move |_| folder.update(|f| *f = parent(f))>
                        "Up"
                    </button>
                </Show>
                <button type="button" on:click=move |_| on_close.run(())>
                    "Close"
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
    fn up_goes_one_folder_towards_the_mod_root() {
        assert_eq!(parent("data/maps/la"), "data/maps");
        assert_eq!(parent("data"), "");
        assert_eq!(parent(""), "");
    }
}
