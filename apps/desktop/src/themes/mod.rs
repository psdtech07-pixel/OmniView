//! Semantic theme tokens for OmniView's paper-and-ink document viewer aesthetic.

use gpui::{Rgba, rgb, rgba};

/// Active visual theme mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
}

impl ThemeMode {
    pub fn toggle(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }

    pub const fn badge_label(self) -> &'static str {
        match self {
            Self::Dark => "☾",
            Self::Light => "☀",
        }
    }

    pub fn is_dark(self) -> bool {
        self == Self::Dark
    }
}

/// Centralized semantic color tokens — views must never hardcode hex values.
///
/// Uses a distinct warm desk (`window_background`) vs. reading sheet (`paper`)
/// contrast so documents visually dominate the interface.
#[derive(Debug, Clone, Copy)]
pub struct ThemeTokens {
    /// Quiet outer canvas / desk behind document sheets.
    pub window_background: Rgba,
    /// Elevated reading surface for rendered documents, sheets, and active tabs.
    pub paper: Rgba,
    /// Header bar, contextual toolbar, and sidebar surface.
    pub surface: Rgba,
    /// Hover fill and subtle active control background.
    pub surface_raised: Rgba,
    /// Recessed control group, code block, and source editor well.
    pub surface_sunken: Rgba,
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_disabled: Rgba,
    pub border_subtle: Rgba,
    /// OmniView ink-teal accent (distinct from IDE blue / Adwaita / Breeze).
    pub accent: Rgba,
    pub accent_soft: Rgba,
    pub on_accent: Rgba,
    pub selection: Rgba,
    pub backdrop: Rgba,
    pub success: Rgba,
    pub warning: Rgba,
    pub danger: Rgba,
}

impl ThemeTokens {
    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self::dark(),
            ThemeMode::Light => Self::light(),
        }
    }

    pub fn dark() -> Self {
        Self {
            window_background: rgb(0x212328),
            paper: rgb(0x26282e),
            surface: rgb(0x191a1e),
            surface_raised: rgb(0x2e3138),
            surface_sunken: rgb(0x131418),
            text_primary: rgb(0xeceae4),
            text_secondary: rgb(0xa8a8a4),
            text_disabled: rgb(0x707278),
            border_subtle: rgb(0x31343b),
            accent: rgb(0x6db6cb),
            accent_soft: rgb(0x1f3a43),
            on_accent: rgb(0x0f191d),
            selection: rgb(0x23444f),
            backdrop: rgba(0x09090b99),
            success: rgb(0x4fb384),
            warning: rgb(0xd9a452),
            danger: rgb(0xe06d67),
        }
    }

    pub fn light() -> Self {
        Self {
            window_background: rgb(0xe4e2db),
            paper: rgb(0xfdfcf9),
            surface: rgb(0xf5f3ee),
            surface_raised: rgb(0xe4e1d9),
            surface_sunken: rgb(0xefede6),
            text_primary: rgb(0x1e2022),
            text_secondary: rgb(0x52565d),
            text_disabled: rgb(0x828489),
            border_subtle: rgb(0xd5d2c9),
            accent: rgb(0x1e6478),
            accent_soft: rgb(0xdcebf0),
            on_accent: rgb(0xfcfcfb),
            selection: rgb(0xc9e2ea),
            backdrop: rgba(0x1c1b1866),
            success: rgb(0x227755),
            warning: rgb(0x9a6412),
            danger: rgb(0xb83832),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles_between_dark_and_light() {
        assert_eq!(ThemeMode::Dark.toggle(), ThemeMode::Light);
        assert_eq!(ThemeMode::Light.toggle(), ThemeMode::Dark);
    }
}
