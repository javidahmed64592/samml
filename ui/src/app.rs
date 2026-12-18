//! The app's screens.
//!
//! For now: the profile list, read-only, once SAMML is set up. Setup and
//! editing come next (see the backlog).

use crate::api;
use leptos::prelude::*;
use samml_manifest::ConfigStatus;

/// The whole window: the profile list once SAMML is set up, or what stands
/// in the way.
#[component]
pub fn App() -> impl IntoView {
    let status = LocalResource::new(api::config_status);
    view! {
        <main>
            <h1>"SAMML"</h1>
            <Suspense fallback=|| view! { <p class="muted">"Loading…"</p> }>
                {move || {
                    status
                        .get()
                        .map(|result| match result.map(|status| setup_message(&status)) {
                            Ok(None) => view! { <ProfileList /> }.into_any(),
                            Ok(Some(message)) => view! { <p>{message}</p> }.into_any(),
                            Err(error) => view! { <p class="error">{error}</p> }.into_any(),
                        })
                }}
            </Suspense>
        </main>
    }
}

/// Every profile, by name.
#[component]
fn ProfileList() -> impl IntoView {
    let profiles = LocalResource::new(api::list_profiles);
    view! {
        <section>
            <h2>"Profiles"</h2>
            <Suspense fallback=|| view! { <p class="muted">"Loading…"</p> }>
                {move || {
                    profiles
                        .get()
                        .map(|result| match result {
                            Ok(profiles) if profiles.is_empty() => {
                                view! { <p class="muted">"No profiles yet."</p> }.into_any()
                            }
                            Ok(profiles) => {
                                view! {
                                    <ul class="profiles">
                                        {profiles
                                            .into_iter()
                                            .map(|profile| view! { <li>{profile.name}</li> })
                                            .collect_view()}
                                    </ul>
                                }
                                    .into_any()
                            }
                            Err(error) => view! { <p class="error">{error}</p> }.into_any(),
                        })
                }}
            </Suspense>
        </section>
    }
}

/// What stops the app from showing the main screens, in words, or `None`
/// if the config is ready.
fn setup_message(status: &ConfigStatus) -> Option<String> {
    match status {
        ConfigStatus::Ready { .. } => None,
        ConfigStatus::Missing => Some("SAMML isn't set up yet: there is no config file.".into()),
        ConfigStatus::Broken { reason } => Some(format!("The config file can't be used: {reason}")),
        ConfigStatus::NeedsAttention { problems, .. } => {
            let problems: Vec<_> = problems.iter().map(|p| p.message.as_str()).collect();
            Some(format!(
                "The config needs attention: {}",
                problems.join("; ")
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use samml_manifest::{AppConfig, ConfigField, ConfigProblem};

    fn config() -> AppConfig {
        AppConfig {
            game_dir: "/games/gta".into(),
            samml_dir: "/data/samml".into(),
            steam_app_id: None,
        }
    }

    #[test]
    fn a_ready_config_shows_the_main_screens() {
        let status = ConfigStatus::Ready { config: config() };
        assert_eq!(setup_message(&status), None);
    }

    #[test]
    fn a_missing_or_broken_config_says_why() {
        assert!(
            setup_message(&ConfigStatus::Missing)
                .unwrap()
                .contains("isn't set up")
        );
        let broken = ConfigStatus::Broken {
            reason: "not JSON".into(),
        };
        assert!(setup_message(&broken).unwrap().ends_with("not JSON"));
    }

    #[test]
    fn a_config_needing_attention_lists_every_problem() {
        let problem = |field, message: &str| ConfigProblem {
            field,
            message: message.into(),
        };
        let status = ConfigStatus::NeedsAttention {
            config: config(),
            problems: vec![
                problem(ConfigField::GameDir, "the game folder is gone"),
                problem(ConfigField::SammlDir, "the SAMML folder is a file"),
            ],
        };
        assert_eq!(
            setup_message(&status).unwrap(),
            "The config needs attention: the game folder is gone; the SAMML folder is a file"
        );
    }
}
