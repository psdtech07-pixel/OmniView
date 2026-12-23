//! Workspace command registry, filtering, and GPUI keybinding definitions.

use gpui::{KeyBinding, actions};

actions!(
    omniview,
    [
        OpenFile,
        ToggleCommandPalette,
        CloseActiveTab,
        CloseOtherTabs,
        CloseAllTabs,
        ReopenClosedTab,
        DuplicateActiveTab,
        NextTab,
        PrevTab,
        ToggleSidebar,
        ToggleTheme,
        ToggleFavorite,
        ToggleFullscreen,
        ToggleSearch,
        ToggleDocumentInfo,
        ZoomIn,
        ZoomOut,
        ResetZoom,
        CopySelection,
        SaveFile,
        SaveAs,
        ToggleEditMode,
        FormatDocument,
        UndoEdit,
        RedoEdit,
        QuitApp,
    ]
);

/// Stable identifier for a palette command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommandId {
    OpenFile,
    ToggleSidebar,
    ToggleTheme,
    ToggleFullscreen,
    CloseActiveTab,
    CloseOtherTabs,
    CloseAllTabs,
    ReopenClosedTab,
    DuplicateActiveTab,
    NextTab,
    PrevTab,
    ToggleFavorite,
    ToggleSearch,
    ToggleDocumentInfo,
    ZoomIn,
    ZoomOut,
    ResetZoom,
    CopySelection,
    SaveFile,
    SaveAs,
    ToggleEditMode,
    FormatDocument,
    UndoEdit,
    RedoEdit,
    QuitApp,
}

/// Metadata displayed inside the command palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandDescriptor {
    pub id: CommandId,
    pub title: &'static str,
    pub category: &'static str,
    pub shortcut: &'static str,
}

pub const COMMANDS: &[CommandDescriptor] = &[
    CommandDescriptor {
        id: CommandId::OpenFile,
        title: "Open File...",
        category: "File",
        shortcut: "Ctrl+O",
    },
    CommandDescriptor {
        id: CommandId::ToggleSidebar,
        title: "Toggle Sidebar",
        category: "View",
        shortcut: "Ctrl+B",
    },
    CommandDescriptor {
        id: CommandId::ToggleTheme,
        title: "Switch Light / Dark Theme",
        category: "View",
        shortcut: "",
    },
    CommandDescriptor {
        id: CommandId::ToggleFullscreen,
        title: "Toggle Fullscreen",
        category: "View",
        shortcut: "F11",
    },
    CommandDescriptor {
        id: CommandId::ToggleSearch,
        title: "Find in Document",
        category: "Document",
        shortcut: "Ctrl+F",
    },
    CommandDescriptor {
        id: CommandId::ToggleDocumentInfo,
        title: "Document Properties",
        category: "Document",
        shortcut: "Ctrl+I",
    },
    CommandDescriptor {
        id: CommandId::ZoomIn,
        title: "Zoom In",
        category: "View",
        shortcut: "Ctrl+=",
    },
    CommandDescriptor {
        id: CommandId::ZoomOut,
        title: "Zoom Out",
        category: "View",
        shortcut: "Ctrl+-",
    },
    CommandDescriptor {
        id: CommandId::ResetZoom,
        title: "Reset Zoom (100%)",
        category: "View",
        shortcut: "Ctrl+0",
    },
    CommandDescriptor {
        id: CommandId::CopySelection,
        title: "Copy Selected Block / Document",
        category: "Document",
        shortcut: "Ctrl+C",
    },
    CommandDescriptor {
        id: CommandId::SaveFile,
        title: "Save Document",
        category: "File",
        shortcut: "Ctrl+S",
    },
    CommandDescriptor {
        id: CommandId::SaveAs,
        title: "Save As...",
        category: "File",
        shortcut: "Ctrl+Shift+S",
    },
    CommandDescriptor {
        id: CommandId::ToggleEditMode,
        title: "Toggle Source Editing",
        category: "Edit",
        shortcut: "Ctrl+E",
    },
    CommandDescriptor {
        id: CommandId::FormatDocument,
        title: "Format JSON / YAML / TOML / XML",
        category: "Edit",
        shortcut: "Ctrl+Shift+F",
    },
    CommandDescriptor {
        id: CommandId::UndoEdit,
        title: "Undo",
        category: "Edit",
        shortcut: "Ctrl+Z",
    },
    CommandDescriptor {
        id: CommandId::RedoEdit,
        title: "Redo",
        category: "Edit",
        shortcut: "Ctrl+Shift+Z",
    },
    CommandDescriptor {
        id: CommandId::ToggleFavorite,
        title: "Toggle Favorite for Active Document",
        category: "Document",
        shortcut: "Ctrl+D",
    },
    CommandDescriptor {
        id: CommandId::DuplicateActiveTab,
        title: "Duplicate Active Tab",
        category: "Tabs",
        shortcut: "",
    },
    CommandDescriptor {
        id: CommandId::NextTab,
        title: "Next Tab",
        category: "Tabs",
        shortcut: "Ctrl+Tab",
    },
    CommandDescriptor {
        id: CommandId::PrevTab,
        title: "Previous Tab",
        category: "Tabs",
        shortcut: "Ctrl+Shift+Tab",
    },
    CommandDescriptor {
        id: CommandId::CloseActiveTab,
        title: "Close Active Tab",
        category: "Tabs",
        shortcut: "Ctrl+W",
    },
    CommandDescriptor {
        id: CommandId::CloseOtherTabs,
        title: "Close Other Tabs",
        category: "Tabs",
        shortcut: "",
    },
    CommandDescriptor {
        id: CommandId::CloseAllTabs,
        title: "Close All Tabs",
        category: "Tabs",
        shortcut: "",
    },
    CommandDescriptor {
        id: CommandId::ReopenClosedTab,
        title: "Reopen Closed Tab",
        category: "Tabs",
        shortcut: "Ctrl+Shift+T",
    },
    CommandDescriptor {
        id: CommandId::QuitApp,
        title: "Quit OmniView",
        category: "App",
        shortcut: "Ctrl+Q",
    },
];

/// Returns commands matching a case-insensitive substring query across title or category.
pub fn filter_commands(query: &str) -> Vec<&'static CommandDescriptor> {
    let trimmed = query.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return COMMANDS.iter().collect();
    }
    COMMANDS
        .iter()
        .filter(|cmd| {
            cmd.title.to_ascii_lowercase().contains(&trimmed)
                || cmd.category.to_ascii_lowercase().contains(&trimmed)
        })
        .collect()
}

/// Default global keybindings registered at startup.
pub fn default_keybindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("ctrl-o", OpenFile, None),
        KeyBinding::new("ctrl-k", ToggleCommandPalette, None),
        KeyBinding::new("ctrl-shift-p", ToggleCommandPalette, None),
        KeyBinding::new("ctrl-w", CloseActiveTab, None),
        KeyBinding::new("ctrl-shift-t", ReopenClosedTab, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PrevTab, None),
        KeyBinding::new("ctrl-b", ToggleSidebar, None),
        KeyBinding::new("ctrl-d", ToggleFavorite, None),
        KeyBinding::new("ctrl-f", ToggleSearch, None),
        KeyBinding::new("ctrl-i", ToggleDocumentInfo, None),
        KeyBinding::new("ctrl-=", ZoomIn, None),
        KeyBinding::new("ctrl-+", ZoomIn, None),
        KeyBinding::new("ctrl--", ZoomOut, None),
        KeyBinding::new("ctrl-0", ResetZoom, None),
        KeyBinding::new("ctrl-c", CopySelection, None),
        KeyBinding::new("ctrl-s", SaveFile, None),
        KeyBinding::new("ctrl-shift-s", SaveAs, None),
        KeyBinding::new("ctrl-e", ToggleEditMode, None),
        KeyBinding::new("ctrl-shift-f", FormatDocument, None),
        KeyBinding::new("ctrl-z", UndoEdit, None),
        KeyBinding::new("ctrl-shift-z", RedoEdit, None),
        KeyBinding::new("f11", ToggleFullscreen, None),
        KeyBinding::new("ctrl-q", QuitApp, None),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_commands_case_insensitively() {
        assert_eq!(filter_commands("").len(), COMMANDS.len());
        let theme_hits = filter_commands("THEME");
        assert_eq!(theme_hits.len(), 1);
        assert_eq!(theme_hits[0].id, CommandId::ToggleTheme);

        let tab_hits = filter_commands("tabs");
        assert!(tab_hits.len() >= 4);
    }
}
