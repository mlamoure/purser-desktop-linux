//! A column header that sorts: a press sorts by the column, a second one reverses it. The
//! column the list is sorted by carries an arrow, up for A to Z or the smallest first, down for
//! the other way round, and says so in its accessible name ("Sort by Payee, sorted ascending").
//! It is a tab stop, as every button is. Its words line up with the cells under it.
//!
//! The piece only draws and reports the press: the page keeps the order and decides what a
//! first press means. [`super::table`] uses it for its sortable columns; a list that draws its
//! own heads (the register, Transactions, Search) uses it directly.
//!
//! ```ignore
//! sort_head("register-sort-payee", "Payee", "Payee", Some(Direction::Ascending))
//!     .on_press(ui::pressed(cx, |this, _, cx| this.sort_by(SortBy::Payee, cx)));
//! ```

use crate::ui;
use gpui::{SharedString, Styled as _};
use gpui_component::button::Button;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Ascending,
    Descending,
}

impl Direction {
    fn arrow(self) -> &'static str {
        match self {
            Direction::Ascending => "↑",
            Direction::Descending => "↓",
        }
    }

    fn words(self) -> &'static str {
        match self {
            Direction::Ascending => "sorted ascending",
            Direction::Descending => "sorted descending",
        }
    }
}

/// The header `title` of the column `name` (they differ where the header is a sign, "✓" for
/// Cleared). `sorted` is the direction while the list is sorted by it.
pub fn sort_head(
    id: impl Into<SharedString>,
    title: &str,
    name: &str,
    sorted: Option<Direction>,
) -> Button {
    let shown = match sorted {
        // A sign's column is as narrow as the sign: no space before the arrow.
        Some(d) if title.chars().count() == 1 => format!("{title}{}", d.arrow()),
        Some(d) => format!("{title} {}", d.arrow()),
        None => title.to_string(),
    };
    ui::quiet_button(id, shown)
        .accessibility_label(spoken(name, sorted))
        // The fill on hover stands out from the words without moving them off the cells' edge.
        .px_1()
        .mx(gpui::rems(-0.25))
}

fn spoken(name: &str, sorted: Option<Direction>) -> String {
    match sorted {
        Some(d) => format!("Sort by {name}, {}", d.words()),
        None => format!("Sort by {name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sorted_header_says_its_direction() {
        assert_eq!(spoken("Payee", None), "Sort by Payee");
        assert_eq!(
            spoken("Payee", Some(Direction::Ascending)),
            "Sort by Payee, sorted ascending"
        );
        assert_eq!(
            spoken("Cleared", Some(Direction::Descending)),
            "Sort by Cleared, sorted descending"
        );
    }
}
