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
