//! The small line icons on buttons, drawn in the text's colour so they
//! follow the button's state. Each is decorative: the button around it
//! carries the words (`aria-label` and `title`).

use leptos::prelude::*;

/// An icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    /// Rename: a pencil.
    Pencil,
    /// Duplicate: two sheets.
    Copy,
    /// Delete: a bin.
    Trash,
    /// Take out of a list: a cross.
    Cross,
    /// Move earlier.
    Up,
    /// Move later.
    Down,
    /// Add.
    Plus,
    /// The handle a row is dragged by: two columns of dots.
    Grip,
    /// Play: a four-pointed star, like the game's menus.
    Star,
    /// Add files to something: a sheet with a plus.
    FilePlus,
    /// Where something goes: a signpost.
    Signpost,
    /// Give something its link again: two chain links.
    Link,
    /// A file.
    File,
    /// A folder.
    Folder,
    /// Drop something here: an arrow into a tray.
    Tray,
    /// Search: a magnifying glass.
    Search,
    /// Something is wrong: a triangle with an exclamation mark.
    Alert,
    /// Something is fine: a tick.
    Check,
    /// Opens outside SAMML: an arrow out of a box.
    External,
    /// Folded away, or (turned down) open: a line chevron.
    Chevron,
}

/// The icon `icon`, `size` pixels square.
pub fn icon(icon: Icon, size: u32) -> impl IntoView {
    let path = match icon {
        Icon::Pencil => "M4 20h4L19 9l-4-4L4 16v4z M13.5 6.5l4 4",
        Icon::Copy => "M9 9h11v11H9z M5 15H4V4h11v1",
        Icon::Trash => "M4 7h16 M10 11v6 M14 11v6 M6 7l1 13h10l1-13 M9 7V4h6v3",
        Icon::Cross => "M6 6l12 12 M18 6L6 18",
        Icon::Up => "M12 19V5 M6 11l6-6 6 6",
        Icon::Down => "M12 5v14 M6 13l6 6 6-6",
        Icon::Plus => "M12 5v14 M5 12h14",
        Icon::FilePlus => "M14 3H6v18h12V7z M14 3v4h4 M12 11v6 M9 14h6",
        Icon::Signpost => "M12 3v18 M12 5h6l2.5 2.5L18 10h-6 M12 13H6l-2.5 2.5L6 18h6",
        Icon::Link => {
            "M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1 M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1"
        }
        Icon::File => "M14 3H6v18h12V7z M14 3v4h4",
        Icon::Folder => "M3 6h6l2 2h10v11H3z",
        Icon::Tray => "M12 3v11 M7 9l5 5 5-5 M4 14v6h16v-6",
        Icon::Search => "M17 10.5a6.5 6.5 0 1 1-13 0a6.5 6.5 0 1 1 13 0z M15 15l5 5",
        Icon::Alert => "M12 3.5L22 20.5H2z M12 10v4.5 M12 17.5v.01",
        Icon::Check => "M5 12.5l4.5 4.5L19 7",
        Icon::External => "M14 4h6v6 M20 4l-9 9 M18 14v6H4V6h6",
        Icon::Chevron => "M9 6l6 6-6 6",
        Icon::Grip => "",
        Icon::Star => "",
    };
    let shape = match icon {
        Icon::Grip => view! {
            <g fill="currentColor" stroke="none">
                <circle cx="9" cy="6" r="1.6"></circle>
                <circle cx="15" cy="6" r="1.6"></circle>
                <circle cx="9" cy="12" r="1.6"></circle>
                <circle cx="15" cy="12" r="1.6"></circle>
                <circle cx="9" cy="18" r="1.6"></circle>
                <circle cx="15" cy="18" r="1.6"></circle>
            </g>
        }
        .into_any(),
        Icon::Star => view! {
            <path d="M1 12 L9 10.5 L12 2 L15 10.5 L23 12 L15 13.5 L12 22 L9 13.5 Z" fill="currentColor" stroke="none"></path>
        }
        .into_any(),
        _ => view! { <path d=path></path> }.into_any(),
    };
    view! {
        <svg
            class="icon"
            width=size
            height=size
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="2"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
        >
            {shape}
        </svg>
    }
}
