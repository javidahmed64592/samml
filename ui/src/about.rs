//! The About card on the settings screen: SAMML's name and version, links
//! to its pages on the web, and that it is a fan-made tool.
//!
//! The version is the workspace's, built in. A link names a `WebPage`; the
//! backend opens its address in the player's browser, and if it can't, the
//! card shows why, with the address to open by hand.

use crate::api;
use crate::icons::{Icon, icon};
use crate::widgets::BrandMark;
use leptos::prelude::*;
use leptos::task::spawn_local;
use samml_manifest::WebPage;

/// SAMML's version, from the workspace's `Cargo.toml`.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// That SAMML has nothing to do with the game's makers. Also in the README.
const NOT_AFFILIATED: &str = "SAMML is a fan-made tool, not affiliated with or endorsed by Rockstar Games or Take-Two Interactive.";

/// The links, in order: the page, its label, what it is.
const LINKS: [(WebPage, &str, &str); 4] = [
    (
        WebPage::Guide,
        "Guide",
        "How to add mods, make profiles and play.",
    ),
    (
        WebPage::HowItWorks,
        "How it works",
        "Where SAMML keeps everything, and what it does to the game folder.",
    ),
    (
        WebPage::Issues,
        "Report a problem",
        "Something not working? Tell us on GitHub.",
    ),
    (
        WebPage::Licence,
        "Licence",
        "Free and open source, under the MIT licence.",
    ),
];

/// The version as shown.
fn version_text() -> String {
    format!("Version {VERSION}")
}

/// The About card.
#[component]
pub fn About() -> impl IntoView {
    let error = RwSignal::new(None::<String>);
    let rows = LINKS
        .into_iter()
        .map(|(page, label, text)| {
            let open = move |_| {
                error.set(None);
                spawn_local(async move {
                    if let Err(message) = api::open_web_page(page).await {
                        error.try_set(Some(message));
                    }
                });
            };
            view! {
                <div class="setting-row">
                    <div class="setting-main">
                        <span class="label">{label}</span>
                        <span class="muted">{text}</span>
                    </div>
                    <button on:click=open>{icon(Icon::External, 16)} "Open"</button>
                </div>
            }
        })
        .collect_view();
    view! {
        <section class="settings-card about">
            <h3>"About"</h3>
            <div class="about-head">
                <BrandMark />
                <div>
                    <p class="about-name">"SAMML"</p>
                    <p class="muted">"San Andreas Mod Manager Linux · " {version_text()}</p>
                </div>
            </div>
            <div class="setting-rows">{rows}</div>
            {move || error.get().map(|message| view! { <p class="error">{message}</p> })}
            <p class="about-notice">{NOT_AFFILIATED}</p>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_readme_says_samml_is_not_affiliated() {
        let readme = include_str!("../../README.md");
        assert!(readme.contains(NOT_AFFILIATED));
    }
}
