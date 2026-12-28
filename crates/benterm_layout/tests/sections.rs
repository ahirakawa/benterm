//! Which sections of the sidebar are folded, and their names in the
//! session file.

use benterm_layout::{FoldedSections, SidebarSection};

#[test]
fn no_section_is_folded_at_first() {
    let folded = FoldedSections::default();
    for section in SidebarSection::ALL {
        assert!(!folded.is_folded(section));
    }
    assert!(folded.names().is_empty());
}

#[test]
fn a_section_folds_and_opens() {
    let mut folded = FoldedSections::default();
    folded.toggle(SidebarSection::Bots);
    assert!(folded.is_folded(SidebarSection::Bots));
    assert!(!folded.is_folded(SidebarSection::Sessions));
    folded.toggle(SidebarSection::Bots);
    assert!(!folded.is_folded(SidebarSection::Bots));

    folded.set(SidebarSection::Sessions, true);
    folded.set(SidebarSection::Sessions, true);
    assert!(folded.is_folded(SidebarSection::Sessions));
    folded.set(SidebarSection::Sessions, false);
    assert!(!folded.is_folded(SidebarSection::Sessions));
}

#[test]
fn the_folded_sections_are_read_back_from_their_names() {
    let mut folded = FoldedSections::default();
    folded.set(SidebarSection::Sessions, true);
    folded.set(SidebarSection::Workspaces, true);

    let names = folded.names();

    assert_eq!(names, vec!["workspaces", "sessions"]);
    assert_eq!(
        FoldedSections::from_names(names.iter().map(String::as_str)),
        folded
    );
}

#[test]
fn a_name_this_build_does_not_know_is_passed_over() {
    let folded = FoldedSections::from_names(["bots", "issues", ""]);
    assert!(folded.is_folded(SidebarSection::Bots));
    assert_eq!(folded.names(), vec!["bots"]);
}

#[test]
fn every_section_is_found_by_its_name() {
    for section in SidebarSection::ALL {
        assert_eq!(SidebarSection::from_name(section.name()), Some(section));
    }
}
