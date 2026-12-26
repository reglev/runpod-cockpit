use super::*;

fn send(app: &mut App, messages: impl IntoIterator<Item = Msg>) {
    for msg in messages {
        let _ = app.update(msg);
    }
}

#[test]
fn language_changes_preserve_navigation_and_translate_existing_events() {
    let mut app = App::new();
    send(&mut app, [Msg::Group(GROUPS[1]), Msg::Refresh]);
    let count = app.entries.len();
    for language in Language::ALL {
        app.change_language(language);
        let labels = language.labels();
        assert_eq!(app.data.profile().name, "flux-studio");
        assert_eq!(app.entries.len(), count);
        assert!(app.status.text().contains(labels.stopped));
        assert!(app.log.text().contains(labels.loaded));
        assert!(app.log.text().contains(labels.refreshed));
    }
    send(&mut app, [Msg::Clear]);
    app.change_language(Language::German);
    assert!(app.log.text().is_empty());
}

#[test]
fn translations_preserve_dynamic_fields() {
    for language in Language::ALL {
        let labels = language.labels();
        for (template, placeholder) in [
            (labels.switch_question, "{name}"),
            (labels.extra_price, "{price}"),
            (labels.size_help, "{size}"),
            (labels.resized, "{size}"),
        ] {
            assert_eq!(
                template.matches(placeholder).count(),
                1,
                "{language}: {template}"
            );
        }
    }
}

#[test]
fn volume_deletion_rechecks_the_whole_selection_at_final_confirmation() {
    let mut app = App::new();
    send(
        &mut app,
        [
            Msg::Open(Dialog::List(List::Volumes)),
            Msg::Toggle(1, true),
            Msg::Toggle(2, true),
            Msg::Open(Dialog::Confirm(Op::DeleteVolumes)),
            Msg::Confirm,
        ],
    );
    assert_eq!(app.dialog, Some(Dialog::FinalVolumeDeletion));
    // Another pod starts using the second volume during confirmation.
    app.data.profiles[3].pod = Pod::Running;
    send(&mut app, [Msg::Confirm]);
    assert_eq!(app.data.volumes[1].gb, Some(80));
    assert_eq!(app.data.volumes[2].gb, Some(150));
}

#[test]
fn start_requires_an_available_volume_even_for_direct_messages() {
    let mut app = App::new();
    app.data.volumes[2].gb = None;
    send(&mut app, [Msg::Group(GROUPS[1]), Msg::Start]);
    assert!(app.starting.is_none());
    assert_eq!(app.data.profile().pod, Pod::Stopped);
}

#[test]
fn banner_can_navigate_across_groups_without_reusing_an_unrelated_pod() {
    let mut app = App::new();
    send(&mut app, [Msg::Group(GROUPS[1])]);
    let target = app.data.active_navigation_target().unwrap();
    assert_eq!(target, 0);
    assert_eq!(app.data.active_on_volume(), None);
    send(&mut app, [Msg::ShowProfile(target)]);
    assert_eq!(app.data.profile().name, "qwen-32b");
    assert_eq!(app.data.active_navigation_target(), None);
    assert_eq!(app.data.profiles[3].pod, Pod::Stopped);
}

#[test]
fn opening_a_pod_changes_group_without_starting_it() {
    let mut app = App::new();
    send(
        &mut app,
        [
            Msg::Open(Dialog::List(List::Pods)),
            Msg::All(true),
            Msg::ShowProfile(3),
        ],
    );
    assert!(app.dialog.is_none());
    assert!(app.selected.is_empty());
    assert_eq!(app.data.profile().group, GROUPS[1]);
    assert_eq!(app.data.profile().name, "flux-studio");
    assert_eq!(app.data.profile().pod, Pod::Stopped);
    assert_eq!(app.data.profiles[0].pod, Pod::Running);
}

#[test]
fn switch_requires_confirmation_and_remembers_group_selection() {
    let mut app = App::new();
    send(
        &mut app,
        [
            Msg::Profile("llama-local".into()),
            Msg::Group(GROUPS[1]),
            Msg::Group(GROUPS[0]),
            Msg::Start,
        ],
    );
    assert_eq!(app.data.profile().name, "llama-local");
    assert_eq!(app.dialog, Some(Dialog::Confirm(Op::Switch)));
    assert_eq!(app.data.profiles[0].pod, Pod::Running);
    send(&mut app, [Msg::Confirm]);
    assert_eq!(app.data.profiles[0].pod, Pod::Missing);
    assert_eq!(app.data.profile().pod, Pod::Running);
}

#[test]
fn cancelled_start_cannot_complete_on_later_tick() {
    let mut app = App::new();
    send(
        &mut app,
        [Msg::Group(GROUPS[1]), Msg::Start, Msg::Group(GROUPS[0])],
    );
    let later = app.starting.unwrap() + Duration::from_secs(4);
    send(&mut app, [Msg::Cancel, Msg::Tick(later)]);
    assert_eq!(app.data.profile().pod, Pod::Stopped);
    send(
        &mut app,
        [Msg::Start, Msg::Tick(later + Duration::from_secs(4))],
    );
    assert_eq!(app.data.profile().pod, Pod::Running);
}

#[test]
fn volumes_only_grow_and_delete_after_second_confirmation() {
    let mut app = App::new();
    send(
        &mut app,
        [
            Msg::Open(Dialog::Resize(1)),
            Msg::Input("79".into()),
            Msg::Apply,
        ],
    );
    assert_eq!(app.data.volumes[1].gb, Some(80));
    send(
        &mut app,
        [
            Msg::Input("100".into()),
            Msg::Apply,
            Msg::Open(Dialog::List(List::Volumes)),
            Msg::Toggle(1, true),
            Msg::Open(Dialog::Confirm(Op::DeleteVolumes)),
            Msg::Confirm,
        ],
    );
    assert_eq!(app.data.volumes[1].gb, Some(100));
    send(&mut app, [Msg::Confirm]);
    assert_eq!(app.data.volumes[1].gb, None);
    assert!(app.data.volumes[0].gb.is_some());
}
