//! The **hub** of the options screen (T10-092): the original's page of links in front of the options pages (`CMSOptionsSelection`), each page opening on its own
//! screen and Back returning to what opened it, in place of one screen with a strip of tabs.
//!
//! A [`OptionsHub`] only says which tab of the [`SettingsScreen`](crate::settings_model::SettingsScreen) each page shows and which pages open from where; the
//! settings stay in the screen, so pending edits, Apply and the countdown work as they did with tabs. Give it to the panel with
//! [`OptionsPanel::with_hub`](crate::options_panel::OptionsPanel::with_hub).

/// One page of the options: the rows of one tab of the settings screen under a caption.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionsPage {
    /// The caption of the page and the text of the link that opens it (the original's are in capitals: `VIDEO OPTIONS`).
    pub title: String,
    /// The tab of the settings screen whose rows the page shows.
    pub tab: usize,
    /// The pages that open from this one, as buttons under its rows (indices into [`OptionsHub::pages`]); Back from them returns here.
    pub links: Vec<usize>,
}

/// The hub: the links of the first screen and the pages they open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionsHub {
    /// What the buttons under the rows say.
    pub buttons: HubButtons,
    /// The pages the hub itself links to, top to bottom (indices into [`OptionsHub::pages`]).
    pub entries: Vec<usize>,
    /// Every page, those of the hub and those that open from another page.
    pub pages: Vec<OptionsPage>,
}

/// The captions of the buttons under the rows of a page; English until a host translates them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HubButtons {
    /// The button that picks a quality for the machine.
    pub auto_detect: String,
    /// The button that puts a page's rows back.
    pub defaults: String,
    /// The button that applies what waits.
    pub apply: String,
    /// The button that leaves the page (only without the original's button bar).
    pub back: String,
}

impl Default for HubButtons {
    fn default() -> Self {
        Self {
            auto_detect: "AUTO DETECT QUALITY".to_owned(),
            defaults: "DEFAULT SETTINGS".to_owned(),
            apply: "APPLY".to_owned(),
            back: "BACK".to_owned(),
        }
    }
}

impl OptionsHub {
    /// A hub, checked: it has at least one entry, every index points at a page, and every page is reached from the hub or from exactly one other page.
    ///
    /// # Errors
    /// What is wrong, in words.
    pub fn new(entries: Vec<usize>, pages: Vec<OptionsPage>) -> Result<Self, String> {
        if entries.is_empty() {
            return Err("the options hub has no entry".to_owned());
        }
        let n = pages.len();
        let bad = entries
            .iter()
            .chain(pages.iter().flat_map(|p| &p.links))
            .find(|&&i| i >= n);
        if let Some(i) = bad {
            return Err(format!("the options hub links to page {i} of {n}"));
        }
        for page in 0..n {
            let opened_by = entries.iter().filter(|&&e| e == page).count()
                + pages
                    .iter()
                    .flat_map(|p| &p.links)
                    .filter(|&&l| l == page)
                    .count();
            if opened_by != 1 {
                return Err(format!(
                    "options page {page} is opened from {opened_by} places, not one"
                ));
            }
        }
        Ok(Self {
            buttons: HubButtons::default(),
            entries,
            pages,
        })
    }

    /// The page `page` opens from, or `None` when the hub itself does.
    pub fn parent_of(&self, page: usize) -> Option<usize> {
        self.pages.iter().position(|p| p.links.contains(&page))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(title: &str, tab: usize, links: &[usize]) -> OptionsPage {
        OptionsPage {
            title: title.to_owned(),
            tab,
            links: links.to_vec(),
        }
    }

    #[test]
    fn a_hub_knows_which_page_opens_from_which() {
        let hub = OptionsHub::new(
            vec![1, 0],
            vec![page("A", 0, &[2]), page("B", 1, &[]), page("C", 2, &[])],
        )
        .unwrap();
        assert_eq!(hub.parent_of(0), None);
        assert_eq!(hub.parent_of(2), Some(0));
    }

    #[test]
    fn a_hub_with_a_bad_link_or_a_page_nobody_opens_is_refused() {
        let pages = || vec![page("A", 0, &[]), page("B", 1, &[])];
        assert!(OptionsHub::new(vec![], pages()).is_err());
        assert!(OptionsHub::new(vec![0, 5], pages()).is_err());
        let unreached = OptionsHub::new(vec![0], pages()).unwrap_err();
        assert!(unreached.contains("page 1"), "{unreached}");
        assert!(OptionsHub::new(vec![0, 1, 1], pages()).is_err());
        assert!(OptionsHub::new(vec![0, 1], pages()).is_ok());
    }
}
