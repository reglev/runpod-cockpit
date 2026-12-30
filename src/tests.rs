use super::*;
use accounts::{Event, Screen};
use live::{CatalogEvent, EditorEvent, PodMigrationEvent};
mod profile_layout;
mod screenshots;
use runpod_cockpit::{
    runpod::{Error as ApiError, Identity, Snapshot},
    vault::{Error as VaultError, Secret},
};

// Feed the account state machine synthetic responses. Dropping the returned
// Tasks in `send` ensures no network or native keychain call is executed.
fn verified_app() -> App {
    let mut app = App::new();
    app.accounts.saved.clear();
    let key = Msg::Account(Event::Key(Secret::new("test-credential".into())));
    assert!(!format!("{key:?}").contains("test-credential"));
    send(
        &mut app,
        [
            key,
            Msg::Account(Event::Check),
            Msg::Account(Event::Checked(Ok(Identity {
                id: "test-user".into(),
                email: "test@example.invalid".into(),
            }))),
        ],
    );
    app
}

#[test]
fn demo_bypasses_automatic_connection_and_shows_the_version() {
    let mut app = App::demo();
    assert_eq!(app.accounts.screen, Screen::Demo);
    assert!(!app.boot_pending);
    assert!(app.accounts.session.is_none());
    let boot = app.update(Msg::Boot);
    assert_eq!(boot.units(), 0);
    assert_eq!(app.accounts.screen, Screen::Demo);
    assert!(app.accounts.session.is_none());
    let version = format!("v{}", crate::VERSION);
    assert!(
        iced_test::simulator(app.view())
            .find(version.as_str())
            .is_ok(),
        "version should be rendered in the demo"
    );
}

#[test]
fn changing_the_key_invalidates_the_previous_connection_check() {
    let mut app = verified_app();
    assert!(app.accounts.verified_account().is_some());
    send(
        &mut app,
        [
            Msg::Account(Event::Key(Secret::new("different".into()))),
            Msg::Account(Event::Save),
        ],
    );
    assert!(app.accounts.verified_account().is_none());
    assert!(!app.accounts.busy);
    send(&mut app, [Msg::Account(Event::Demo)]);
    assert_eq!(app.accounts.screen, Screen::Demo);
    assert!(app.accounts.form.key.expose().is_empty());
}

#[test]
fn unavailable_keyring_allows_temporary_access_and_disconnect_clears_session() {
    let mut app = verified_app();
    send(
        &mut app,
        [
            Msg::Account(Event::Save),
            Msg::Account(Event::Saved(Err(VaultError::Unavailable))),
        ],
    );
    assert_eq!(app.accounts.screen, Screen::Setup);
    assert!(app.accounts.saved.is_empty());
    send(
        &mut app,
        [
            Msg::Account(Event::Temporary),
            Msg::Account(Event::Loaded(std::sync::Arc::new(Snapshot {
                pods: Ok(vec![]),
                volumes: Err(ApiError::Forbidden),
                balance: Ok(10.),
            }))),
        ],
    );
    assert_eq!(app.accounts.screen, Screen::Dashboard);
    assert_eq!(
        app.accounts.session.as_ref().unwrap().source,
        accounts::Source::Temporary
    );
    assert!(app.accounts.form.key.expose().is_empty());
    send(&mut app, [Msg::Account(Event::Disconnect)]);
    assert_eq!(app.accounts.screen, Screen::Setup);
    assert!(app.accounts.session.is_none());
    assert!(app.accounts.saved.is_empty());
}

fn send(app: &mut App, messages: impl IntoIterator<Item = Msg>) {
    for msg in messages {
        let _ = app.update(msg);
    }
}

fn click(app: &mut App, label: &'static str) {
    let mut ui = iced_test::Simulator::with_size(
        iced::Settings::default(),
        Size::new(860., 640.),
        app.view(),
    );
    ui.click(label).unwrap();
    let messages: Vec<_> = ui.into_messages().collect();
    assert!(!messages.is_empty(), "No action for {label}");
    send(app, messages);
}

fn click_offline(app: &mut App, label: &'static str) {
    let mut ui = iced_test::Simulator::with_size(
        iced::Settings::default(),
        Size::new(860., 640.),
        app.view(),
    );
    ui.click(label).unwrap();
    let messages: Vec<_> = ui.into_messages().collect();
    assert!(!messages.is_empty(), "No action for {label}");
    for message in messages {
        let task = app.update(message);
        assert_eq!(task.units(), 0, "Unexpected background action for {label}");
    }
}

#[test]
fn auto_migration_is_opt_in_and_tracks_the_new_pod_without_retrying_the_source() {
    use live::{
        Event as Live, Tab,
        starts::{Message, State, msg},
    };
    use std::sync::Arc;
    let mut app = verified_app();
    let labels = app.language.labels();
    let pod: runpod_cockpit::runpod::Pod = serde_json::from_value(serde_json::json!({
        "id":"source","name":"test","cost":0.8,"gpu":{"id":"gpu","count":1},
        "dataCenterId":"EU-CZ-1","cloud":"SECURE","status":"EXITED","actions":["start","terminate"],
        "mounts":{"network":[{"volumeId":"vol1","path":"/workspace"}]}
    }))
    .unwrap();
    let volumes = serde_json::from_str(
        r#"[{"id":"vol1","name":"models","type":"STANDARD","size":10,"dataCenter":"EU-CZ-1"}]"#,
    )
    .unwrap();
    send(
        &mut app,
        [
            Msg::Account(Event::Temporary),
            Msg::Account(Event::Loaded(Arc::new(Snapshot {
                pods: Ok(vec![pod.clone()]),
                volumes: Ok(volumes),
                balance: Ok(1.),
            }))),
            Msg::Live(Live::Tab(Tab::Pods)),
        ],
    );
    click(&mut app, labels.start);
    assert_eq!(app.live.starts.seconds, 30);
    assert!(!app.live.editor.as_ref().unwrap().auto_migrate);
    click(&mut app, labels.auto_migrate);
    click(&mut app, labels.confirm);
    assert!(app.live.starts.jobs["source"].migration.is_some());
    let mut replacement = pod;
    replacement.id = "target".into();
    replacement.status = "PROVISIONING".into();
    send(
        &mut app,
        [msg(Message::Migrated(
            "source".into(),
            Arc::new(replacement),
        ))],
    );
    assert!(matches!(
        app.live.starts.jobs["source"].state,
        State::Migrated(_)
    ));
    assert!(!app.live.starts.jobs["source"].active());
    assert!(matches!(
        app.live.starts.jobs["target"].state,
        State::Checking(_)
    ));
    let snapshot = app
        .accounts
        .session
        .as_ref()
        .unwrap()
        .snapshot
        .as_ref()
        .unwrap();
    let pods = snapshot.pods.as_ref().unwrap();
    assert_eq!(pods.len(), 2);
    assert_eq!(pods[1].status, "EXITED");
    assert!(pods.iter().all(|p| p.uses_volume("vol1")));
}

#[test]
fn live_retry_is_visible_cancellable_and_does_not_recreate_a_pod() {
    use live::{
        Event as Live, Tab,
        starts::{Message, State, msg},
    };
    use runpod_cockpit::runpod::start::Failure;
    use std::sync::Arc;
    let mut app = verified_app();
    app.change_language(Language::English);
    let labels = app.language.labels();
    let pods = serde_json::from_str(
        r#"[{"id":"pod1","name":"work","status":"EXITED",
        "actions":["start","terminate"],"cost":0.4,"gpu":{"id":"gpu","count":1}}]"#,
    )
    .unwrap();
    send(
        &mut app,
        [
            Msg::Account(Event::Temporary),
            Msg::Account(Event::Loaded(Arc::new(Snapshot {
                pods: Ok(pods),
                volumes: Ok(vec![]),
                balance: Ok(10.),
            }))),
            Msg::Live(Live::Tab(Tab::Pods)),
        ],
    );
    click(&mut app, labels.start);
    click(&mut app, labels.confirm);
    assert!(app.live.busy);
    let refused = || {
        msg(Message::Result(
            "pod1".into(),
            Err(Failure::Refused {
                message: "HTTP 400 · No GPU available".into(),
                capacity: true,
            }),
        ))
    };
    send(&mut app, [refused()]);
    assert!(!app.live.busy);
    let job = &app.live.starts.jobs["pod1"];
    let State::Waiting(at, _) = job.state else {
        panic!("no retry scheduled")
    };
    assert!(app.live.starts.due(at - Duration::from_secs(1)).is_none());
    assert!(app.live.starts.due(at).is_some());
    click(&mut app, labels.end_retry);
    assert!(!app.live.starts.pending());
    send(&mut app, [msg(Message::Due("pod1".into()))]);
    assert!(!app.live.busy);
    click(&mut app, labels.start);
    send(&mut app, [msg(Message::Retry(false))]);
    click(&mut app, labels.confirm);
    send(&mut app, [refused()]);
    assert!(matches!(
        app.live.starts.jobs["pod1"].state,
        State::Failed(_)
    ));
    assert!(!app.live.starts.pending());
}

#[test]
fn live_profiles_tab_switches_kind_without_loading_or_mutating_live_state() {
    use live::Tab;
    use runpod_plugin_api::Kind;
    use std::sync::Arc;

    let mut app = verified_app();
    app.change_language(Language::English);
    let labels = app.language.labels();
    let snapshot = Arc::new(Snapshot {
        pods: Ok(vec![]),
        volumes: Ok(vec![]),
        balance: Ok(10.),
    });
    send(
        &mut app,
        [
            Msg::Account(Event::Temporary),
            Msg::Account(Event::Loaded(snapshot.clone())),
        ],
    );
    let assert_unchanged = |app: &App| {
        assert!(!app.accounts.busy);
        assert!(!app.live.busy);
        assert!(app.live.notice.is_none());
        assert!(app.live.editor.is_none());
        assert!(!app.live.starts.pending());
        assert!(app.live.starts.jobs.is_empty());
        assert!(app.live.transfers.active.is_empty());
        assert!(!app.live.transfers.picking);
        assert!(app.accounts.saved.is_empty());
        let session = app.accounts.session.as_ref().unwrap();
        assert_eq!(session.source, accounts::Source::Temporary);
        assert!(Arc::ptr_eq(session.snapshot.as_ref().unwrap(), &snapshot));
    };

    click_offline(&mut app, labels.profiles_tab);
    assert_eq!(app.live.tab, Tab::Profiles);
    assert_eq!(app.live.profiles.kind, Kind::Llm);
    assert_unchanged(&app);

    for (kind, label) in [
        (Kind::Comfyui, labels.comfy),
        (Kind::Llm, labels.llm),
        (Kind::Comfyui, labels.comfy),
    ] {
        click_offline(&mut app, label);
        assert_eq!(app.live.tab, Tab::Profiles);
        assert_eq!(app.live.profiles.kind, kind);
        assert_unchanged(&app);
    }
}

#[test]
fn empty_lane_space_navigates_to_the_matching_live_section() {
    let mut app = verified_app();
    app.design = Design::Paper;
    send(
        &mut app,
        [
            Msg::Account(Event::Temporary),
            Msg::Account(Event::Loaded(std::sync::Arc::new(Snapshot {
                pods: Ok(vec![]),
                volumes: Ok(vec![]),
                balance: Ok(0.),
            }))),
        ],
    );
    for (x, tab) in [(130., live::Tab::Pods), (690., live::Tab::Volumes)] {
        app.live.tab = live::Tab::Overview;
        let mut ui = iced_test::Simulator::with_size(
            iced::Settings::default(),
            Size::new(860., 640.),
            app.view(),
        );
        ui.point_at(iced::Point::new(x, 550.));
        ui.simulate(iced_test::simulator::click());
        let messages = ui.into_messages().collect::<Vec<_>>();
        assert_eq!(messages.len(), 1);
        send(&mut app, messages);
        assert_eq!(app.live.tab, tab);
    }
}

#[test]
fn navigation_shortcuts_respect_modifiers_and_open_forms() {
    use iced::keyboard::{self, Key, Modifiers};
    use shortcuts::Shortcut;
    let keypress = |letter: &str, modifier| {
        let iced::Event::Keyboard(mut event) =
            iced_test::simulator::press_key(Key::Character(letter.into()), None)
        else {
            unreachable!()
        };
        if let keyboard::Event::KeyPressed { modifiers, .. } = &mut event {
            *modifiers = modifier;
        }
        Shortcut::pressed(event)
    };
    assert!(keypress("v", Modifiers::COMMAND).is_none());
    assert!(keypress("p", Modifiers::NONE).is_none());
    assert!(keypress("p", Modifiers::COMMAND | Modifiers::SHIFT).is_none());
    let mut app = pod_form();
    let shortcut = keypress("p", Modifiers::COMMAND).unwrap();
    send(&mut app, [shortcut.clone()]);
    assert!(app.live.editor.is_some());
    assert_eq!(app.live.tab, live::Tab::Gpus);
    send(&mut app, [Msg::Live(live::Event::Cancel), shortcut]);
    assert_eq!(app.live.tab, live::Tab::Pods);
    send(&mut app, [keypress("N", Modifiers::COMMAND).unwrap()]);
    assert_eq!(app.live.tab, live::Tab::Volumes);
}

fn pod_form() -> App {
    use live::{Event as Live, Tab};
    use runpod_cockpit::runpod::catalog::{Cloud, Location, Offer, Stock};
    use std::sync::Arc;
    let mut app = verified_app();
    app.change_language(Language::English);
    let labels = app.language.labels();
    let offer = Offer {
        id: "test-gpu".into(),
        name: "Test GPU".into(),
        memory: 24,
        count: 1,
        cloud: Cloud::Secure,
        hourly: 0.5,
        location: Location {
            id: "DC-1".into(),
            name: "Test DC".into(),
            availability: Stock::High,
        },
    };
    send(
        &mut app,
        [
            Msg::Account(Event::Temporary),
            Msg::Account(Event::Loaded(Arc::new(Snapshot {
                pods: Ok(vec![]),
                volumes: Ok(vec![]),
                balance: Ok(10.),
            }))),
            Msg::Live(Live::Tab(Tab::Gpus)),
            Msg::Live(Live::Catalog(CatalogEvent::Offers(Ok(Arc::new(vec![
                offer,
            ]))))),
        ],
    );
    click(&mut app, labels.deploy);
    app
}

#[test]
fn pod_dialog_explains_invalid_input_and_reaches_confirmation_at_minimum_size() {
    use live::{Edit, Event as Live};
    let mut app = pod_form();
    let labels = app.language.labels();
    click(&mut app, labels.review_pod);
    assert!(
        iced_test::simulator(app.view())
            .find(labels.need_name)
            .is_ok()
    );
    send(
        &mut app,
        [Msg::Live(Live::Editor(EditorEvent::Edit(Edit::Name(
            "sample".into(),
        ))))],
    );
    assert!(
        iced_test::simulator(app.view())
            .find(labels.need_image)
            .is_ok()
    );
    send(
        &mut app,
        [Msg::Live(Live::Editor(EditorEvent::Edit(Edit::Image(
            "test/image:latest".into(),
        ))))],
    );
    click(&mut app, labels.review_pod);
    click(&mut app, labels.back);
    assert_eq!(app.live.editor.as_ref().unwrap().name, "sample");
    click(&mut app, labels.review_pod);
    assert!(!app.live.busy);
    click(&mut app, labels.create_now);
    assert!(app.live.busy);
}

#[test]
fn live_deploy_keeps_editor_open_on_capacity_refusal_and_retries_without_recreating() {
    use live::{Edit, Event as Live, ImageEvent, Tab};
    use runpod_cockpit::runpod::{
        Pod,
        catalog::{Cloud, Location, Offer, Stock},
        images::Template,
        start::Failure,
    };
    use std::sync::Arc;
    let mut app = verified_app();
    app.change_language(Language::English);
    let labels = app.language.labels();
    send(
        &mut app,
        [
            Msg::Account(Event::Temporary),
            Msg::Account(Event::Loaded(Arc::new(Snapshot {
                pods: Ok(vec![]),
                volumes: Ok(vec![]),
                balance: Ok(10.),
            }))),
        ],
    );
    click(&mut app, labels.gpu_finder);
    assert_eq!(app.live.tab, Tab::Gpus);
    let offer = Offer {
        id: "NVIDIA GeForce RTX 3070".into(),
        name: "RTX 3070".into(),
        memory: 8,
        count: 1,
        cloud: Cloud::Secure,
        hourly: 0.26,
        location: Location {
            id: "EU-CZ-1".into(),
            name: "EU-CZ-1".into(),
            availability: Stock::High,
        },
    };
    send(
        &mut app,
        [Msg::Live(Live::Catalog(CatalogEvent::Offers(Ok(
            Arc::new(vec![offer]),
        ))))],
    );
    click(&mut app, labels.deploy);
    send(
        &mut app,
        [Msg::Live(Live::Editor(EditorEvent::Edit(Edit::Name(
            "ollama".into(),
        ))))],
    );
    click(&mut app, labels.browse_images);
    let templates: Vec<Template> = serde_json::from_str(
        r#"[{"id":"ollama-cuda","name":"Ollama CUDA","image":"ollama/ollama:latest","disk":40,
            "official":false,"verified":true,"category":"NVIDIA","serverless":false,
            "gpuCompatibility":{"incompatibleGpuTypeIds":[]},
            "stats":{"deployersLast30Days":100}}]"#,
    )
    .unwrap();
    send(
        &mut app,
        [Msg::Live(Live::Images(ImageEvent::Loaded(Ok(Arc::new(
            templates,
        )))))],
    );
    click(&mut app, labels.use_template);
    let form = app.live.editor.as_ref().unwrap();
    assert!(form.template);
    assert_eq!(form.selected_image.as_ref().unwrap().name, "Ollama CUDA");
    click(&mut app, labels.review_pod);
    click(&mut app, labels.create_now);
    assert!(app.live.busy);
    assert!(app.live.editor.is_some());
    send(
        &mut app,
        [Msg::Live(Live::Editor(EditorEvent::Deployed(Err(
            Failure::Refused {
                capacity: true,
                message: "HTTP 409 GPU_UNAVAILABLE".into(),
            },
        ))))],
    );
    assert!(!app.live.busy);
    let form = app.live.editor.as_ref().expect("editor should stay open");
    assert_eq!(
        form.selected_image
            .as_ref()
            .map(|template| template.id.as_str()),
        Some("ollama-cuda")
    );
    click(&mut app, labels.create_now);
    assert!(app.live.busy);
    let pod: Pod = serde_json::from_value(serde_json::json!({
        "id":"pod-ollama","name":"ollama","cost":0.26,"gpu":{"id":"NVIDIA GeForce RTX 3070",
            "count":1},
        "dataCenterId":"EU-CZ-1","cloud":"SECURE","status":"PROVISIONING","actions":["start",
            "terminate"]
    }))
    .unwrap();
    send(
        &mut app,
        [Msg::Live(Live::Editor(EditorEvent::Deployed(Ok(
            Arc::new(pod),
        ))))],
    );
    assert!(!app.live.busy);
    assert_eq!(app.live.tab, Tab::Pods);
    assert!(app.live.editor.is_none());
    let snapshot = app
        .accounts
        .session
        .as_ref()
        .unwrap()
        .snapshot
        .as_ref()
        .unwrap();
    let pods = snapshot.pods.as_ref().unwrap();
    assert_eq!(pods.len(), 1);
    assert_eq!(pods[0].id, "pod-ollama");
    assert_eq!(pods[0].name, "ollama");
}

#[test]
fn catalog_filters_and_preserves_form_values_for_both_selection_modes() {
    use live::{Edit, Event as Live, ImageEvent};
    use runpod_cockpit::runpod::images::Template;
    let mut app = pod_form();
    let labels = app.language.labels();
    send(
        &mut app,
        [Msg::Live(Live::Editor(EditorEvent::Edit(Edit::Name(
            "studio".into(),
        ))))],
    );
    click(&mut app, labels.browse_images);
    let templates: Vec<Template> = serde_json::from_str(
        r#"[
        {"id":"base","name":"Base","image":"example/base:v1","disk":20,"official":true,
        "verified":false,"category":"NVIDIA","serverless":false,
        "gpuCompatibility":{"incompatibleGpuTypeIds":[]},"stats":{"deployersLast30Days":32}},
        {"id":"big","name":"Huge","image":"example/studio:cu128","disk":90,"official":true,
        "verified":false,"category":"NVIDIA","serverless":false,
        "gpuCompatibility":{"minVramInGb":80,"incompatibleGpuTypeIds":[]},
        "stats":{"deployersLast30Days":30}},
        {"id":"small","name":"Studio","image":"example/studio:cu128","disk":50,"official":true,
        "verified":false,"category":"NVIDIA","serverless":false,
        "gpuCompatibility":{"minVramInGb":24,"incompatibleGpuTypeIds":[]},
        "stats":{"deployersLast30Days":10}}
    ]"#,
    )
    .unwrap();
    let search = || Msg::Live(Live::Images(ImageEvent::Search("STUDIO cu128".into())));
    send(
        &mut app,
        [
            Msg::Live(Live::Images(ImageEvent::Loaded(Ok(std::sync::Arc::new(
                templates,
            ))))),
            search(),
        ],
    );
    click(&mut app, labels.use_image);
    let form = app.live.editor.as_ref().unwrap();
    assert_eq!(form.image, "example/studio:cu128");
    assert!(!form.template);
    assert_eq!(form.size, "50");
    send(
        &mut app,
        [Msg::Live(Live::Editor(EditorEvent::Edit(Edit::Size(
            "100".into(),
        ))))],
    );
    click(&mut app, labels.browse_images);
    send(&mut app, [search()]);
    click(&mut app, labels.use_template);
    let form = app.live.editor.as_ref().unwrap();
    assert_eq!(form.image, "small");
    assert!(form.template);
    assert_eq!(form.name, "studio");
    assert_eq!(form.size, "100");
    assert!(form.review.is_none());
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
    send(&mut app, [Msg::Account(accounts::Event::Demo)]);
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

#[test]
fn replacement_picker_opens_and_loads_alternatives() {
    use live::{Event as Live, Tab};
    use runpod_cockpit::runpod::catalog::{Cloud, Location, Offer, Stock};
    use std::sync::Arc;
    let mut app = verified_app();
    app.change_language(Language::English);
    let labels = app.language.labels();
    let pod: runpod_cockpit::runpod::Pod = serde_json::from_value(serde_json::json!({
        "id":"source","name":"work","cost":0.8,"gpu":{"id":"gpu","count":1},
        "dataCenterId":"EU-CZ-1","cloud":"SECURE","status":"EXITED","actions":["start","terminate"],
        "mounts":{"network":[{"volumeId":"vol1","path":"/workspace"}]}
    }))
    .unwrap();
    let volumes = serde_json::from_str(
        r#"[{"id":"vol1","name":"models","type":"STANDARD","size":10,"dataCenter":"EU-CZ-1"}]"#,
    )
    .unwrap();
    send(
        &mut app,
        [
            Msg::Account(Event::Temporary),
            Msg::Account(Event::Loaded(Arc::new(Snapshot {
                pods: Ok(vec![pod]),
                volumes: Ok(volumes),
                balance: Ok(1.),
            }))),
            Msg::Live(Live::Tab(Tab::Pods)),
        ],
    );
    click(&mut app, labels.start);
    click(&mut app, labels.other_gpu);
    assert!(app.live.transfers.picking, "picker should open");
    assert!(app.live.busy, "catalog request should be pending");
    let offer = Offer {
        id: "gpu".into(),
        name: "GPU".into(),
        memory: 24,
        count: 1,
        cloud: Cloud::Secure,
        hourly: 0.8,
        location: Location {
            id: "EU-CZ-1".into(),
            name: "EU-CZ-1".into(),
            availability: Stock::High,
        },
    };
    send(
        &mut app,
        [Msg::Live(Live::Editor(EditorEvent::AlternativesLoaded(
            Ok(Arc::new(vec![offer])),
        )))],
    );
    assert!(app.live.transfers.alternatives.is_some());
    assert!(!app.live.busy);
    click(&mut app, labels.select_offer);
    click(&mut app, labels.migrate_now);
    assert!(app.live.transfers.busy("source"));
    let cancel = app.live.transfers.active["source"].cancel.clone();
    send(
        &mut app,
        [
            Msg::Live(Live::Editor(EditorEvent::Open(live::Draft::Pod(
                "source".into(),
                runpod_cockpit::runpod::operations::Action::Start,
            )))),
            Msg::Live(Live::PodMigration(PodMigrationEvent::Cancel(
                "source".into(),
            ))),
        ],
    );
    assert!(app.live.editor.is_none());
    assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
    assert!(app.live.transfers.busy("source"));
}

#[test]
fn replacement_picker_handles_community_pod_without_datacenter_or_network_volume() {
    use live::{Event as Live, Tab};
    use runpod_cockpit::runpod::catalog::{Cloud, Location, Offer, Stock};
    use std::sync::Arc;
    let mut app = verified_app();
    app.change_language(Language::English);
    let labels = app.language.labels();
    let pod: runpod_cockpit::runpod::Pod = serde_json::from_value(serde_json::json!({
        "id":"local","name":"work","cost":0.6,"gpu":{"id":"gpu","count":1},
        "dataCenterId":null,"cloud":"COMMUNITY","status":"EXITED","actions":["start","terminate"],
        "mounts":{"persistent":{"size":20,"path":"/workspace"}}
    }))
    .unwrap();
    send(
        &mut app,
        [
            Msg::Account(Event::Temporary),
            Msg::Account(Event::Loaded(Arc::new(Snapshot {
                pods: Ok(vec![pod]),
                volumes: Ok(vec![]),
                balance: Ok(1.),
            }))),
            Msg::Live(Live::Tab(Tab::Pods)),
        ],
    );
    click(&mut app, labels.start);
    assert!(
        iced_test::simulator(app.view())
            .find(labels.auto_migrate)
            .is_err(),
        "auto_migrate must not be offered for a pod with a local disk"
    );
    let form = app.live.editor.as_ref().unwrap();
    let plan = form.migration.as_ref().unwrap();
    assert!(!form.auto_migrate);
    assert_eq!(plan.cloud, Cloud::Community);
    assert!(plan.location.is_empty());
    assert!(plan.mounts.is_empty());
    assert_eq!(
        plan.disk,
        Some(runpod_cockpit::runpod::LocalDisk {
            size: 20,
            path: "/workspace".into(),
        })
    );
    let offer = Offer {
        id: "gpu".into(),
        name: "GPU".into(),
        memory: 24,
        count: 1,
        cloud: Cloud::Community,
        hourly: 0.7,
        location: Location {
            id: "US-KS-2".into(),
            name: "US-KS-2".into(),
            availability: Stock::High,
        },
    };
    assert!(!plan.needs_s3(&offer));
    click(&mut app, labels.other_gpu);
    assert!(app.live.transfers.picking, "picker should open");
    assert!(app.live.busy, "catalog request should be pending");
    send(
        &mut app,
        [Msg::Live(Live::Editor(EditorEvent::AlternativesLoaded(
            Ok(Arc::new(vec![offer])),
        )))],
    );
    assert!(app.live.transfers.alternatives.is_some());
    assert!(!app.live.busy);
    click(&mut app, labels.select_offer);
    assert!(!app.live.transfers.picking);
    assert!(
        iced_test::simulator(app.view())
            .find(labels.s3_key)
            .is_err(),
        "no S3 key prompt should be shown"
    );
    assert!(
        iced_test::simulator(app.view())
            .find(labels.save_key)
            .is_err(),
        "no S3 key action should be shown"
    );
    click(&mut app, labels.migrate_now);
    assert!(app.live.transfers.busy("local"));
    assert!(app.live.notice.is_none());
    assert!(app.live.transfers.s3_secret.is_none());
    assert!(!app.live.transfers.s3_unavailable);
}

#[test]
fn community_local_disk_migration_accepts_offer_without_datacenter_or_s3() {
    use live::{Event as Live, Tab};
    use runpod_cockpit::runpod::catalog::{Cloud, Location, Offer, Stock};
    use std::sync::Arc;
    let mut app = verified_app();
    app.change_language(Language::English);
    let labels = app.language.labels();
    let pod: runpod_cockpit::runpod::Pod = serde_json::from_value(serde_json::json!({
        "id":"local","name":"work","cost":0.13,"gpu":{"id":"RTX 3070","count":1},
        "dataCenterId":null,"cloud":"COMMUNITY","status":"EXITED","locked":false,
        "actions":["start","terminate"],
        "mounts":{"persistent":{"size":20,"path":"/workspace"}}
    }))
    .unwrap();
    send(
        &mut app,
        [
            Msg::Account(Event::Temporary),
            Msg::Account(Event::Loaded(Arc::new(Snapshot {
                pods: Ok(vec![pod]),
                volumes: Ok(vec![]),
                balance: Ok(1.),
            }))),
            Msg::Live(Live::Tab(Tab::Pods)),
        ],
    );
    click(&mut app, labels.start);
    click(&mut app, labels.other_gpu);
    assert!(app.live.transfers.picking, "picker should open");
    assert!(app.live.busy, "catalog request should be pending");
    let offer = Offer {
        id: "RTX 3070".into(),
        name: "RTX 3070".into(),
        memory: 8,
        count: 1,
        cloud: Cloud::Community,
        hourly: 0.13,
        location: Location {
            id: String::new(),
            name: String::new(),
            availability: Stock::Low,
        },
    };
    send(
        &mut app,
        [Msg::Live(Live::Editor(EditorEvent::AlternativesLoaded(
            Ok(Arc::new(vec![offer])),
        )))],
    );
    assert!(app.live.transfers.alternatives.is_some());
    assert!(!app.live.busy);
    assert!(
        iced_test::simulator(app.view())
            .find(labels.select_offer)
            .is_ok(),
        "select_offer should be shown"
    );
    assert!(
        iced_test::simulator(app.view()).find(labels.empty).is_err(),
        "offer list should not be empty"
    );
    click(&mut app, labels.select_offer);
    assert!(!app.live.transfers.picking);
    let form = app.live.editor.as_ref().unwrap();
    let selected = form.replacement.as_ref().unwrap();
    assert_eq!(selected.id, "RTX 3070");
    assert_eq!(selected.cloud, Cloud::Community);
    assert_eq!(selected.hourly, 0.13);
    assert!(selected.location.id.is_empty());
    assert!(selected.location.name.is_empty());
    assert_eq!(selected.location.availability, Stock::Low);
    let plan = form.migration.as_ref().unwrap();
    assert!(!plan.needs_s3(selected));
    assert!(
        iced_test::simulator(app.view())
            .find(labels.s3_key)
            .is_err(),
        "no S3 key prompt should be shown"
    );
    assert!(
        iced_test::simulator(app.view())
            .find(labels.save_key)
            .is_err(),
        "no S3 key action should be shown"
    );
    click(&mut app, labels.migrate_now);
    assert!(app.live.transfers.busy("local"));
    assert!(app.live.notice.is_none());
    assert!(app.live.transfers.s3_secret.is_none());
    assert!(!app.live.transfers.s3_unavailable);
}
