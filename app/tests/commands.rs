//! The command registry is the single source of keys, palette entries and the key list; these
//! tests keep it consistent and in line with DESIGN.md §6.

use purser_desktop::commands::{
    self, CHART, COMMANDS, CommandId, Group, INPUT, LIST, LIST_NOT_TYPING, NOT_TYPING,
    PANEL_SEPARATOR, PERIOD_NOT_TYPING, SHELL, TREE,
};
use std::collections::{HashMap, HashSet};

#[test]
fn every_command_has_one_spec_and_its_action_round_trips() {
    let mut seen = HashSet::new();
    for s in COMMANDS {
        assert!(seen.insert(s.id), "{:?} twice", s.id);
        assert_eq!(commands::id_of(s.action().as_ref()), Some(s.id));
        assert_eq!(commands::spec(s.id).id, s.id);
    }
}

#[test]
fn every_action_has_a_key_and_a_pointer_path() {
    // L4: every action has a key and a pointer path. A command without its own key is reached
    // from the keyboard through the palette, so it must be listed there.
    for s in COMMANDS {
        assert!(
            !s.keys.is_empty() || s.palette,
            "{:?} has no key and is not in the palette",
            s.id
        );
        assert!(
            !s.pointer.trim().is_empty(),
            "{:?} has no pointer path",
            s.id
        );
        assert!(!s.help.trim().is_empty(), "{:?} has no help text", s.id);
    }
}

#[test]
fn no_key_does_two_things_in_one_context() {
    let mut map: HashMap<(&str, &str), CommandId> = HashMap::new();
    for s in COMMANDS {
        for k in s.keys {
            if let Some(other) = map.insert((s.context, k), s.id) {
                panic!("{k} in {} is both {other:?} and {:?}", s.context, s.id);
            }
        }
    }
}

#[test]
fn palette_names_are_unique() {
    let mut names = HashSet::new();
    for s in COMMANDS.iter().filter(|s| s.palette) {
        assert!(names.insert(s.title("Agent")), "{} twice", s.name);
    }
}

#[test]
fn keys_match_design_section_6() {
    // DESIGN.md §6, key by key.
    let expected: &[(&str, CommandId)] = &[
        ("/", CommandId::Search),
        ("j", CommandId::SelectNext),
        ("k", CommandId::SelectPrev),
        ("down", CommandId::SelectNext),
        ("up", CommandId::SelectPrev),
        ("enter", CommandId::OpenItem),
        ("a", CommandId::Ask),
        ("c", CommandId::HaveChange),
        ("p", CommandId::AskAboutPage),
        ("shift-j", CommandId::ExtendNext),
        ("ctrl-a", CommandId::SelectAll),
        ("shift-k", CommandId::ExtendPrev),
        ("ctrl-enter", CommandId::Send),
        ("ctrl-k", CommandId::OpenPalette),
        ("ctrl-.", CommandId::ToggleAgentPanel),
        ("n", CommandId::AddItem),
        ("escape", CommandId::Dismiss),
        ("?", CommandId::ShowKeys),
        // §6 "arrows … chart days": on a chart, ← and → step through its days too.
        ("left", CommandId::PrevDay),
        ("right", CommandId::NextDay),
        // §6: [ and ] jump between a balance forecast's scheduled days (#36).
        ("[", CommandId::PrevScheduled),
        ("]", CommandId::NextScheduled),
        // §6: g folds the account page's chart (#50).
        ("g", CommandId::ToggleChart),
        // §6: f is the account page's favorite star (#106).
        ("f", CommandId::ToggleFavorite),
    ];
    for (key, id) in expected {
        assert!(
            commands::spec(*id).keys.contains(key),
            "{key} should be {id:?}"
        );
    }
}

#[test]
fn single_letter_keys_never_fire_while_typing() {
    for s in COMMANDS {
        for k in s.keys {
            let single = k.chars().count() == 1;
            // A list's (and a chart's, a list that also steps with ← →) element holds no
            // text field, so its single keys (j, k, [ and ]) cannot fire while typing.
            if single && s.context != LIST && s.context != LIST_NOT_TYPING && s.context != CHART {
                assert!(
                    [NOT_TYPING, PERIOD_NOT_TYPING].contains(&s.context),
                    "{k} ({:?}) would fire in a text field: {}",
                    s.id,
                    s.context
                );
            }
        }
    }
    for s in COMMANDS {
        assert!(
            [
                SHELL,
                NOT_TYPING,
                LIST,
                LIST_NOT_TYPING,
                INPUT,
                PANEL_SEPARATOR,
                CHART,
                TREE,
                PERIOD_NOT_TYPING
            ]
            .contains(&s.context),
            "{:?} uses an unknown context {}",
            s.id,
            s.context
        );
    }
}

#[test]
fn the_shared_names_follow_server_1334() {
    let names: Vec<String> = COMMANDS
        .iter()
        .filter(|s| s.palette)
        .map(|s| s.title("Ledger"))
        .collect();
    for want in [
        "Overview",
        "Needs attention",
        "Bills & income",
        "Ask Ledger",
        "Have Ledger change…",
        "Ask about this page",
        "Sync now",
        "Add transaction",
    ] {
        assert!(
            names.iter().any(|n| n == want),
            "{want} missing from {names:?}"
        );
    }
}

#[test]
fn keys_read_as_people_write_them() {
    assert_eq!(commands::display_key("ctrl-k"), "Ctrl+K");
    assert_eq!(commands::display_key("ctrl-."), "Ctrl+.");
    assert_eq!(commands::display_key("shift-j"), "Shift+J");
    assert_eq!(commands::display_key("escape"), "Esc");
    assert_eq!(commands::display_key("?"), "?");
    assert_eq!(commands::display_key("j"), "j");
    assert_eq!(commands::display_keys(&["j", "down"]), "j, ↓");
    assert_eq!(commands::aria_keys(&["ctrl-k"]), "Control+K");
    assert_eq!(commands::aria_keys(&["a", "shift-j"]), "A Shift+J");
}

#[test]
fn groups_cover_every_command() {
    for s in COMMANDS {
        assert!(Group::ALL.contains(&s.group));
    }
}
