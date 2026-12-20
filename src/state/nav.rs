//! Moving between the pages, and back.

use super::*;

impl RewindUiState {
    /// Opens the settings on one page and tab.
    pub fn open_settings(&mut self, page: SettingsCategory, tab: usize) {
        self.settings_category = page;
        self.settings_tab = tab;
        self.settings_search.clear();
        self.navigate(NavTab::Settings);
    }

    pub fn navigate(&mut self, tab: NavTab) {
        if self.active_tab != tab {
            self.history.truncate(self.history_idx + 1);
            self.history.push(tab);
            self.history_idx = self.history.len() - 1;
            self.active_tab = tab;
        }
    }

    pub fn can_go_back(&self) -> bool {
        self.history_idx > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.history_idx + 1 < self.history.len()
    }

    pub fn go_back(&mut self) {
        if self.can_go_back() {
            self.history_idx -= 1;
            self.active_tab = self.history[self.history_idx];
        }
    }

    pub fn go_forward(&mut self) {
        if self.can_go_forward() {
            self.history_idx += 1;
            self.active_tab = self.history[self.history_idx];
        }
    }
}
