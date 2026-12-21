//! A profile's game saves: the slots of the game's Load Game menu, each
//! taken or free, with when a taken one was last saved. What the slots are
//! is a hint by the heading, not a paragraph.
//!
//! While the profile is deployed they are the saves in the game, which
//! change while playing, so they are read again whenever the window gets
//! the focus back (after the game), as well as whenever the plan reloads
//! (after deploying or removing). Hidden while game saves aren't kept per
//! profile, which the deploy bar explains.

use crate::api;
use crate::widgets::Hint;
use leptos::ev;
use leptos::prelude::*;
use samml_manifest::{DeployPlan, SaveSlot};
use wasm_bindgen::JsValue;

/// How many save slots the game's Load Game menu has.
const GAME_SLOTS: u32 = 8;

/// The game saves of the profile `slug`, whose deploy plan is `plan`.
#[component]
pub fn SaveSlots(slug: String, plan: LocalResource<Result<DeployPlan, String>>) -> impl IntoView {
    let slug = StoredValue::new(slug);
    let saves = LocalResource::new(move || {
        plan.track();
        let slug = slug.get_value();
        async move { api::profile_saves(&slug).await }
    });
    let focus = window_event_listener(ev::focus, move |_| saves.refetch());
    on_cleanup(move || focus.remove());
    let swapped = move || {
        plan.get()
            .and_then(Result::ok)
            .is_some_and(|plan| plan.kept.saves_not_swapped.is_none())
    };

    view! {
        <Transition fallback=|| ()>
            {move || {
                if !swapped() {
                    return None;
                }
                let view = match saves.get()? {
                    Ok(saves) => {
                        view! {
                            <div class="save-slots">
                                <h3>"Game saves" <Hint text=caption(saves.in_game) /></h3>
                                <ul>
                                    {cells(&saves.slots)
                                        .into_iter()
                                        .map(|(slot, save)| cell(slot, save))
                                        .collect_view()}
                                </ul>
                            </div>
                        }
                            .into_any()
                    }
                    Err(error) => view! { <p class="error">{error}</p> }.into_any(),
                };
                Some(view)
            }}
        </Transition>
    }
}

/// One slot: its number, and when it was last saved or that it is free.
fn cell(slot: u32, save: Option<SaveSlot>) -> impl IntoView {
    let taken = save.is_some();
    let when = match save.map(|save| save.modified_ms) {
        None => view! { <span class="when">"Free"</span> }.into_any(),
        Some(None) => view! { <span class="when">"Saved"</span> }.into_any(),
        Some(Some(ms)) => {
            let (date, time) = (local_date(ms), local_time(ms));
            view! {
                <span class="when">{date}</span>
                <span class="when">{time}</span>
            }
            .into_any()
        }
    };
    view! {
        <li class:taken=taken>
            <span class="slot">{slot}</span>
            {when}
        </li>
    }
}

/// Slots 1 to 8, and any taken one past them, each with the save in it if
/// it is taken.
fn cells(saves: &[SaveSlot]) -> Vec<(u32, Option<SaveSlot>)> {
    let last = saves
        .iter()
        .map(|save| save.slot)
        .max()
        .unwrap_or(0)
        .max(GAME_SLOTS);
    (1..=last)
        .filter_map(|slot| {
            let save = saves.iter().find(|save| save.slot == slot).cloned();
            (slot <= GAME_SLOTS || save.is_some()).then_some((slot, save))
        })
        .collect()
}

/// What the slots are: the profile's own, or, while it is deployed, the
/// ones in the game.
fn caption(in_game: bool) -> &'static str {
    if in_game {
        "This profile is in the game, so these are the saves there now. They stay with the profile when you remove it from the game."
    } else {
        "This profile's saves, by slot in the game's Load Game menu. They go into the game when the profile is deployed."
    }
}

/// The date `ms` milliseconds after the Unix epoch, in the player's
/// language and time zone ("20 Dec 2026").
fn local_date(ms: u64) -> String {
    local(ms, "dateStyle", "medium")
}

/// The time of day `ms` milliseconds after the Unix epoch, in the player's
/// language and time zone ("14:32").
fn local_time(ms: u64) -> String {
    local(ms, "timeStyle", "short")
}

/// `ms` milliseconds after the Unix epoch, formatted by the browser with
/// the one `Intl.DateTimeFormat` option `style`.
fn local(ms: u64, option: &str, style: &str) -> String {
    let options = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&options, &option.into(), &style.into());
    let format = js_sys::Intl::DateTimeFormat::new(&js_sys::Array::new(), &options);
    #[allow(clippy::cast_precision_loss)] // exact below 2^53 ms, far beyond any save
    let date = js_sys::Date::new(&JsValue::from_f64(ms as f64));
    format
        .format()
        .call1(&format, &date)
        .ok()
        .and_then(|text| text.as_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn save(slot: u32) -> SaveSlot {
        SaveSlot {
            slot,
            modified_ms: Some(1),
        }
    }

    #[test]
    fn the_eight_slots_show_which_are_taken() {
        let shown = cells(&[save(2), save(5)]);
        let taken: Vec<(u32, bool)> = shown.iter().map(|(n, s)| (*n, s.is_some())).collect();
        assert_eq!(
            taken,
            [
                (1, false),
                (2, true),
                (3, false),
                (4, false),
                (5, true),
                (6, false),
                (7, false),
                (8, false),
            ]
        );
        assert_eq!(cells(&[]).len(), 8);
    }

    #[test]
    fn a_save_past_slot_eight_is_shown_after_them() {
        let slots: Vec<u32> = cells(&[save(1), save(12)])
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        assert_eq!(slots, [1, 2, 3, 4, 5, 6, 7, 8, 12]);
    }

    #[test]
    fn the_caption_says_whether_these_are_the_saves_in_the_game() {
        assert!(caption(true).contains("the saves there now"));
        assert!(caption(false).contains("go into the game when the profile is deployed"));
    }
}
