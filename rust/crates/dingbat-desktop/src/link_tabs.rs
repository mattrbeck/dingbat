//! Which of the Link Cable window's tabs shows.
use crate::sys::imgui::*;
use dingbat_core::ord_enum;

ord_enum! {
    pub enum LinkTab {
        ltOnline,  // anyone, anywhere (online_link.rs)
        ltLocal,   // another window on this computer (auto-pairs over localhost)
        ltNetwork, // Host/Join by address (TCP)
    }
}
pub use LinkTab::*;

#[derive(Clone, Copy, Debug)]
pub struct LinkTabs {
    pub tab: LinkTab, // the tab showing (this run only)
    pick: bool,       // `tab` was asked for and has not been drawn yet
}

impl LinkTabs {
    pub fn new() -> LinkTabs {
        LinkTabs { tab: ltOnline, pick: false }
    }

    /// Open the window at `tab` (the command line's links). A new bar draws
    /// its first tab once before it takes a pick, so the pick holds, and
    /// `tab` with it, until that tab has drawn.
    pub fn ask(&mut self, tab: LinkTab) {
        self.tab = tab;
        self.pick = true;
    }

    /// igBeginTabItem for `tab`: true when its contents are to be drawn, and
    /// then igEndTabItem is due.
    pub fn begin(&mut self, tab: LinkTab) -> bool {
        let label = match tab {
            ltOnline => "Online",
            ltLocal => "This computer",
            ltNetwork => "Over the network",
        };
        let flags = if self.pick && tab == self.tab { ImGuiTabItemFlags_SetSelected as i32 } else { 0 };
        let drawn = igBeginTabItem(label, None, flags);
        if drawn && tab == self.tab {
            self.pick = false;
        } else if drawn && !self.pick {
            self.tab = tab;
        }
        drawn
    }
}
