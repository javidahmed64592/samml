//! SAMML's pages on the web (the guide, how SAMML works, where to report a
//! problem, the licence), and opening one in the player's browser.
//!
//! The addresses are built here from the workspace's `repository`, so the
//! frontend can only name a [`WebPage`], never send an address to open.
//! Opening runs `xdg-open` without waiting for the browser, which may keep
//! running long after.

use anyhow::{Result, anyhow};
use samml_manifest::WebPage;
use std::process::Command;

/// SAMML's repository, from the workspace's `Cargo.toml`.
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// The issue form for reporting a problem, in `.github/ISSUE_TEMPLATE/`.
const BUG_REPORT: &str = "bug_report.yml";

/// The address of `page`.
pub fn url(page: WebPage) -> String {
    match page {
        WebPage::Guide => format!("{REPOSITORY}#readme"),
        WebPage::HowItWorks => format!("{REPOSITORY}/blob/main/docs/how_it_works.md"),
        WebPage::Issues => format!("{REPOSITORY}/issues/new?template={BUG_REPORT}"),
        WebPage::Licence => format!("{REPOSITORY}/blob/main/LICENSE"),
    }
}

/// Opens `page` in the player's browser. Fails, giving the address to open
/// by hand, if `xdg-open` can't be run.
pub fn open(page: WebPage) -> Result<()> {
    let url = url(page);
    let mut child = Command::new("xdg-open")
        .arg(&url)
        .spawn()
        .map_err(|error| {
            anyhow!("Couldn't open your browser (xdg-open: {error}). The page is {url}")
        })?;
    // Waited for on its own thread, so it doesn't linger as a zombie.
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_is_on_the_repository_over_https() {
        for page in [
            WebPage::Guide,
            WebPage::HowItWorks,
            WebPage::Issues,
            WebPage::Licence,
        ] {
            let url = url(page);
            assert!(
                url.starts_with("https://github.com/javidahmed64592/samml"),
                "{url}"
            );
        }
        assert!(url(WebPage::HowItWorks).ends_with("/docs/how_it_works.md"));
        assert!(url(WebPage::Issues).ends_with("/issues/new?template=bug_report.yml"));
        assert!(url(WebPage::Licence).ends_with("/LICENSE"));
    }

    #[test]
    fn the_pages_in_the_repository_are_there() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for page in [WebPage::HowItWorks, WebPage::Licence] {
            let url = url(page);
            let path = url.split("/blob/main/").nth(1).unwrap();
            assert!(root.join(path).is_file(), "{path}");
        }
        let form = root.join(".github/ISSUE_TEMPLATE").join(BUG_REPORT);
        assert!(form.is_file(), "{}", form.display());
    }
}
