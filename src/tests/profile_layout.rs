use super::*;
use crate::domain::RunToken;
use crate::live::EditorEvent;
use live::profiles::actions::{Action, Confirm, Running, Stage};
use runpod_plugin_api::{Catalog, Kind, Profile};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const PROFILE: &str = "studio-profile";

fn synthetic_catalog() -> Arc<Catalog> {
    Arc::new(Catalog {
        protocol: 1,
        plugin: Kind::Llm.id().into(),
        active: Some(PROFILE.into()),
        profiles: vec![
            Profile {
                id: PROFILE.into(),
                engine: "llm".into(),
                pod_name: Some("studio-pod".into()),
                volume_name: Some("studio-models".into()),
                gpu: Some("NVIDIA RTX 4090".into()),
                location: Some("EU-CZ-1".into()),
            },
            Profile {
                id: "archive".into(),
                engine: "llm".into(),
                pod_name: Some("archive-pod".into()),
                volume_name: Some("archive-models".into()),
                gpu: None,
                location: None,
            },
        ],
    })
}

fn synthetic_logs() -> VecDeque<String> {
    (0..500)
        .map(|index| {
            format!(
                "[{index:04}] synthetic profile output: downloading model shard {} of 500; no \
                    script was executed",
                index % 37
            )
        })
        .collect()
}

fn studio_pod() -> runpod_cockpit::runpod::Pod {
    serde_json::from_value(serde_json::json!({
        "id": "studio-pod-id",
        "name": "studio-pod",
        "status": "RUNNING",
        "cost": 0.0,
        "mounts": {"network": [{"volumeId": "studio-models", "path": "/workspace"}]}
    }))
    .unwrap()
}

fn profiles_app(language: Language) -> App {
    profiles_app_with_pods(language, Vec::new())
}

fn profiles_app_with_pods(language: Language, pods: Vec<runpod_cockpit::runpod::Pod>) -> App {
    let mut app = verified_app();
    app.change_language(language);
    send(
        &mut app,
        [
            Msg::Account(Event::Temporary),
            Msg::Account(Event::Loaded(Arc::new(Snapshot {
                pods: Ok(pods),
                volumes: Ok(vec![]),
                balance: Ok(12.5),
            }))),
            Msg::Live(live::Event::Tab(live::Tab::Profiles)),
        ],
    );
    let browser = &mut app.live.profiles;
    browser.kind = Kind::Llm;
    browser.options.auto = false;
    let group = browser.current_mut();
    group.selection.root = "/synthetic/profiles/layout/project".into();
    group.selection.id = Some(PROFILE.into());
    group.data = Some(synthetic_catalog());
    group.loading = None;
    group.failed = false;
    browser.log.lines = synthetic_logs();
    browser.log.action = Some(Action::Tunnel);
    browser.log.profile = Some(PROFILE.into());
    app
}

fn screen(app: &App, size: Size) -> iced_test::Simulator<'_, Msg> {
    iced_test::Simulator::with_size(iced::Settings::default(), size, app.view())
}

fn assert_on_screen<T: iced_test::selector::Bounded>(
    target: &T,
    size: Size,
    what: &str,
    case: &str,
) {
    let bounds = target.bounds();
    let visible = target
        .visible_bounds()
        .unwrap_or_else(|| panic!("{case}: {what} is not visible on screen"));
    let epsilon = 0.5;
    assert!(
        bounds.x >= -epsilon
            && bounds.y >= -epsilon
            && bounds.x + bounds.width <= size.width + epsilon
            && bounds.y + bounds.height <= size.height + epsilon,
        "{case}: {what} bounds {bounds:?} exceed screen {size:?}"
    );
    assert!(
        visible.x >= -epsilon
            && visible.y >= -epsilon
            && visible.x + visible.width <= size.width + epsilon
            && visible.y + visible.height <= size.height + epsilon,
        "{case}: {what} visible bounds {visible:?} exceed screen {size:?}"
    );
    assert!(
        (visible.width - bounds.width).abs() <= 1.0
            && (visible.height - bounds.height).abs() <= 1.0,
        "{case}: {what} is clipped: bounds {bounds:?}, visible {visible:?}"
    );
}

fn assert_text_visible(app: &App, size: Size, text: &str, case: &str) {
    let mut ui = screen(app, size);
    let target = ui
        .find(text)
        .unwrap_or_else(|error| panic!("{case}: {text:?} not found: {error:?}"));
    assert_on_screen(&target, size, text, case);
}

fn find_text_containing(
    app: &App,
    size: Size,
    needle: &str,
    case: &str,
) -> iced_test::selector::Target {
    let mut ui = screen(app, size);
    let selector = |candidate: iced_test::selector::Candidate<'_>| match candidate {
        iced_test::selector::Candidate::Text { content, .. } if content.contains(needle) => {
            Some(iced_test::selector::Target::from(candidate))
        }
        _ => None,
    };
    ui.find(selector)
        .unwrap_or_else(|error| panic!("{case}: text containing {needle:?} not found: {error:?}"))
}

fn click_capture(app: &mut App, size: Size, label: &str, case: &str) -> Msg {
    let mut ui = screen(app, size);
    let target = ui
        .click(label)
        .unwrap_or_else(|error| panic!("{case}: cannot click {label:?}: {error:?}"));
    assert_on_screen(&target, size, label, case);
    let messages: Vec<Msg> = ui.into_messages().collect();
    assert_eq!(
        messages.len(),
        1,
        "{case}: expected one action for {label:?}"
    );
    messages.into_iter().next().unwrap()
}

fn apply_offline(app: &mut App, message: Msg, case: &str) {
    let task = app.update(message);
    assert_eq!(
        task.units(),
        0,
        "{case}: action started real background work"
    );
}

fn assert_confirm_disabled(app: &mut App, size: Size, label: &str, case: &str) {
    assert!(
        !app.live.profiles.can_confirm(),
        "{case}: Confirm should be disabled"
    );
    let mut ui = screen(app, size);
    let target = ui
        .click(label)
        .unwrap_or_else(|error| panic!("{case}: cannot find {label:?}: {error:?}"));
    assert_on_screen(&target, size, label, case);
    let messages: Vec<Msg> = ui.into_messages().collect();
    assert!(
        messages.is_empty(),
        "{case}: disabled {label:?} emitted {messages:?}"
    );
}

fn profile_message(message: Msg) -> live::profiles::Message {
    match message {
        Msg::Live(live::Event::Profiles(message)) => message,
        other => panic!("expected a Profiles message, got {other:?}"),
    }
}

#[test]
fn live_profiles_fit_the_screen_and_work_offline_in_all_languages() {
    for language in Language::ALL {
        for size in [Size::new(860., 640.), Size::new(1180., 820.)] {
            let case = format!("{language:?} {}x{}", size.width, size.height);
            let mut app = profiles_app_with_pods(language, vec![studio_pod()]);
            app.live.profiles.health.report = Some(live::profiles::actions::ProfileStatus {
                volume: live::profiles::actions::VolumeState::Ready,
                pod: live::profiles::actions::PodState::RunningUnresponsive,
                tunnel: live::profiles::actions::TunnelState::Missing,
                total: live::profiles::actions::TotalState::NotReady,
            });
            let labels = language.labels();

            for label in [
                labels.start,
                labels.profile_check,
                labels.remove_pod,
                labels.rename,
                labels.profile_tunnel_missing,
                labels.profile_volume_ready,
            ] {
                assert_text_visible(&app, size, label, &case);
            }

            // Start only opens confirmation. Confirm must not be applied here:
            // that would authorize a live workflow.
            let message = click_capture(&mut app, size, labels.start, &case);
            assert!(
                matches!(
                    profile_message(message.clone()),
                    live::profiles::Message::Start
                ),
                "{case}: Start emitted {message:?}"
            );
            apply_offline(&mut app, message, &case);
            assert_eq!(
                app.live.profiles.review.pending,
                Some(Confirm::Start),
                "{case}: Start should wait for confirmation"
            );
            assert_text_visible(&app, size, labels.profile_start_question, &case);
            let message = click_capture(&mut app, size, labels.confirm, &case);
            assert!(
                matches!(profile_message(message), live::profiles::Message::Confirm),
                "{case}: Confirm emitted the wrong action"
            );
            let message = click_capture(&mut app, size, labels.cancel, &case);
            assert!(
                matches!(
                    profile_message(message.clone()),
                    live::profiles::Message::Dismiss
                ),
                "{case}: Cancel emitted {message:?}"
            );
            apply_offline(&mut app, message, &case);
            assert!(app.live.profiles.review.pending.is_none());

            // Stop (remove pod) also only opens confirmation.
            let message = click_capture(&mut app, size, labels.remove_pod, &case);
            assert!(
                matches!(
                    profile_message(message.clone()),
                    live::profiles::Message::Stop
                ),
                "{case}: remove_pod emitted {message:?}"
            );
            apply_offline(&mut app, message, &case);
            assert_eq!(
                app.live.profiles.review.pending,
                Some(Confirm::Stop),
                "{case}: remove_pod should wait for confirmation"
            );
            assert_text_visible(&app, size, labels.profile_stop_question, &case);
            assert_confirm_disabled(&mut app, size, labels.confirm, &case);
            let message = Msg::Live(live::Event::Profiles(live::profiles::Message::ConfirmName(
                "wrong-pod".into(),
            )));
            apply_offline(&mut app, message, &case);
            assert_confirm_disabled(&mut app, size, labels.confirm, &case);
            let message = Msg::Live(live::Event::Profiles(live::profiles::Message::ConfirmName(
                "studio-pod".into(),
            )));
            apply_offline(&mut app, message, &case);
            assert!(
                app.live.profiles.can_confirm(),
                "{case}: matching pod name should enable Stop confirmation"
            );
            let message = click_capture(&mut app, size, labels.confirm, &case);
            assert!(
                matches!(profile_message(message), live::profiles::Message::Confirm),
                "{case}: Confirm emitted the wrong action"
            );
            let message = click_capture(&mut app, size, labels.cancel, &case);
            assert!(
                matches!(
                    profile_message(message.clone()),
                    live::profiles::Message::Dismiss
                ),
                "{case}: Cancel emitted {message:?}"
            );
            apply_offline(&mut app, message, &case);
            assert!(app.live.profiles.review.pending.is_none());

            // Rename opens its form, but confirmation is not applied because
            // it would write project files and saved preferences.
            let message = click_capture(&mut app, size, labels.rename, &case);
            assert!(
                matches!(
                    profile_message(message.clone()),
                    live::profiles::Message::RenameStart
                ),
                "{case}: Rename emitted {message:?}"
            );
            apply_offline(&mut app, message, &case);
            assert_eq!(app.live.profiles.rename.editing.as_deref(), Some(PROFILE));
            for label in [labels.profile_new_name, labels.apply, labels.cancel] {
                assert_text_visible(&app, size, label, &case);
            }
            let message = click_capture(&mut app, size, labels.cancel, &case);
            assert!(
                matches!(
                    profile_message(message.clone()),
                    live::profiles::Message::RenameCancel
                ),
                "{case}: Rename cancel emitted {message:?}"
            );
            apply_offline(&mut app, message, &case);
            assert!(app.live.profiles.rename.editing.is_none());

            // A real check would contact Runpod, so only verify the
            // rendered control and its message.
            let message = click_capture(&mut app, size, labels.profile_check, &case);
            assert!(
                matches!(profile_message(message), live::profiles::Message::Check),
                "{case}: profile_check emitted the wrong action"
            );
            assert!(app.live.profiles.running.is_none());

            // Synthetic running state with lots of logs; no script or cloud call.
            let browser = &mut app.live.profiles;
            browser.log.lines = synthetic_logs();
            browser.log.action = Some(Action::Start);
            browser.log.profile = Some(PROFILE.into());
            browser.running = Some(Running {
                token: RunToken::new(),
                cancel: Arc::new(AtomicBool::new(false)),
                action: Action::Start,
                kind: Kind::Llm,
                quiet: false,
                attempt: 1,
                stage: Stage::Downloading,
                started: Instant::now() - Duration::from_secs(12),
                cancelling: false,
            });

            let stage = find_text_containing(&app, size, labels.profile_stage_downloading, &case);
            assert_on_screen(&stage, size, labels.profile_stage_downloading, &case);

            let message = click_capture(&mut app, size, labels.cancel, &case);
            assert!(
                matches!(
                    profile_message(message.clone()),
                    live::profiles::Message::Cancel
                ),
                "{case}: running cancel emitted {message:?}"
            );
            apply_offline(&mut app, message, &case);
            let running = app.live.profiles.running.as_ref().expect("synthetic run");
            assert!(running.cancelling, "{case}: cancel should request stopping");
            assert!(
                running.cancel.load(Ordering::Relaxed),
                "{case}: synthetic cancellation is not marked"
            );
        }
    }
}

#[test]
fn live_profiles_quiet_status_check_keeps_checking_label_and_profile_selection() {
    for language in Language::ALL {
        for size in [Size::new(860., 640.), Size::new(1180., 820.)] {
            let case = format!("{language:?} {}x{}", size.width, size.height);
            let mut app = profiles_app(language);
            let labels = language.labels();
            app.live.profiles.running = Some(Running {
                token: RunToken::new(),
                cancel: Arc::new(AtomicBool::new(false)),
                action: Action::Status,
                kind: Kind::Llm,
                quiet: true,
                attempt: 1,
                stage: Stage::Preparing,
                started: Instant::now(),
                cancelling: false,
            });
            assert!(app.live.profiles.health.report.is_none());

            assert_text_visible(&app, size, labels.profile_status_checking, &case);
            let mut ui = screen(&app, size);
            assert!(
                ui.find(labels.profile_stage_preparing).is_err(),
                "{case}: preparing stage must stay hidden during a status check"
            );

            let profile_label = ui
                .find(labels.profile)
                .unwrap_or_else(|error| panic!("{case}: profile label not found: {error:?}"));
            let engine_badge = ui
                .find("llm")
                .unwrap_or_else(|error| panic!("{case}: engine badge not found: {error:?}"));
            let profile_label = profile_label.bounds();
            let engine_badge = engine_badge.bounds();
            let pick_left = profile_label.x + profile_label.width + 6.0;
            let pick_right = engine_badge.x - 9.0 - 6.0;
            assert!(
                pick_right > pick_left,
                "{case}: profile picker has no visible width"
            );
            // The selected profile remains rendered as a picker while a quiet
            // status check is running; the switch itself is covered by the
            // Browser state tests without coordinate-based popup simulation.
        }
    }
}

#[test]
fn live_profiles_banner_selects_active_profile_during_quiet_status() {
    let archive: runpod_cockpit::runpod::Pod = serde_json::from_value(serde_json::json!({
        "id": "archive-pod-id",
        "name": "archive-pod",
        "status": "RUNNING",
        "cost": 0.0,
        "mounts": {"network": [{"volumeId": "archive-vol", "path": "/workspace"}]}
    }))
    .unwrap();
    for language in Language::ALL {
        for size in [Size::new(860., 640.), Size::new(1180., 820.)] {
            let case = format!("{language:?} {}x{}", size.width, size.height);
            let mut app = profiles_app_with_pods(language, vec![archive.clone()]);
            app.live.profiles.running = Some(Running {
                token: RunToken::new(),
                cancel: Arc::new(AtomicBool::new(false)),
                action: Action::Status,
                kind: Kind::Llm,
                quiet: true,
                attempt: 1,
                stage: Stage::Preparing,
                started: Instant::now(),
                cancelling: false,
            });

            let message = click_capture(&mut app, size, "● archive", &case);
            assert!(
                matches!(
                    profile_message(message),
                    live::profiles::Message::Select(id) if id == "archive"
                ),
                "{case}: active profile banner emitted the wrong action"
            );
        }
    }
}

#[test]
fn live_profiles_quiet_status_check_shows_tunnel_repair_and_opens_confirm() {
    for language in Language::ALL {
        for size in [Size::new(860., 640.), Size::new(1180., 820.)] {
            let case = format!("{language:?} {}x{}", size.width, size.height);
            let mut app = profiles_app(language);
            let labels = language.labels();
            app.live.profiles.health.report = Some(live::profiles::actions::ProfileStatus {
                volume: live::profiles::actions::VolumeState::Ready,
                pod: live::profiles::actions::PodState::Ready,
                tunnel: live::profiles::actions::TunnelState::Missing,
                total: live::profiles::actions::TotalState::NotReady,
            });
            app.live.profiles.running = Some(Running {
                token: RunToken::new(),
                cancel: Arc::new(AtomicBool::new(false)),
                action: Action::Status,
                kind: Kind::Llm,
                quiet: true,
                attempt: 1,
                stage: Stage::Preparing,
                started: Instant::now(),
                cancelling: false,
            });

            assert_text_visible(&app, size, labels.profile_repair_tunnel, &case);
            let message = click_capture(&mut app, size, labels.profile_repair_tunnel, &case);
            assert!(
                matches!(
                    profile_message(message.clone()),
                    live::profiles::Message::Repair
                ),
                "{case}: repair emitted {message:?}"
            );
            apply_offline(&mut app, message, &case);
            assert_eq!(
                app.live.profiles.review.pending,
                Some(Confirm::Tunnel),
                "{case}: tunnel repair should open its confirmation"
            );
            assert_text_visible(&app, size, labels.profile_tunnel_warning, &case);
        }
    }
}

#[test]
fn live_profiles_plugin_dialog_fits_and_waits_for_source_and_workspace_in_all_languages() {
    let size = Size::new(860., 640.);
    for language in Language::ALL {
        let case = format!("{language:?} 860x640");
        let mut app = profiles_app(language);
        let labels = language.labels();

        let message = click_capture(&mut app, size, labels.plugin_add, &case);
        assert!(
            matches!(
                profile_message(message.clone()),
                live::profiles::Message::Plugin(live::profiles::plugins::Event::Open)
            ),
            "{case}: add plugin emitted {message:?}"
        );
        // Opening starts discovery in the returned task. Dropping it keeps the
        // test offline and avoids running filesystem or directory work.
        let _ = app.update(message);
        assert!(
            app.live.profiles.plugins.dialog.is_some(),
            "{case}: add plugin did not open the dialog"
        );

        for label in [
            labels.plugin_source,
            labels.plugin_workspace,
            labels.cancel,
            labels.plugin_install,
        ] {
            assert_text_visible(&app, size, label, &case);
        }

        let assert_install_disabled = |app: &mut App, case: &str| {
            let mut ui = screen(app, size);
            let target = ui.click(labels.plugin_install).unwrap_or_else(|error| {
                panic!("{case}: cannot find {:?}: {error:?}", labels.plugin_install)
            });
            assert_on_screen(&target, size, labels.plugin_install, case);
            let messages: Vec<Msg> = ui.into_messages().collect();
            assert!(
                messages.is_empty(),
                "{case}: disabled install emitted {messages:?}"
            );
        };
        assert_install_disabled(&mut app, &case);

        let source = Msg::Live(live::Event::Profiles(live::profiles::Message::Plugin(
            live::profiles::plugins::Event::Source("/synthetic/plugin".into()),
        )));
        apply_offline(&mut app, source, &case);
        assert_install_disabled(&mut app, &case);

        let destination = Msg::Live(live::Event::Profiles(live::profiles::Message::Plugin(
            live::profiles::plugins::Event::Destination("/synthetic/workspace".into()),
        )));
        apply_offline(&mut app, destination, &case);

        let message = click_capture(&mut app, size, labels.plugin_install, &case);
        assert!(
            matches!(
                profile_message(message),
                live::profiles::Message::Plugin(live::profiles::plugins::Event::Install)
            ),
            "{case}: install emitted the wrong action"
        );
        // Do not apply Install: that would start real workspace setup.
    }
}

#[test]
fn live_deploy_retry_controls_stay_visible_without_scrolling_at_minimum_size() {
    use live::{Edit, Event as Live};
    use runpod_cockpit::runpod::start::Failure;

    for language in Language::ALL {
        let mut app = super::pod_form();
        app.change_language(language);
        let labels = language.labels();
        send(
            &mut app,
            [
                Msg::Live(Live::Editor(EditorEvent::Edit(Edit::Name("sample".into())))),
                Msg::Live(Live::Editor(EditorEvent::Edit(Edit::Image(
                    "test/image:latest".into(),
                )))),
            ],
        );
        click(&mut app, labels.review_pod);
        click(&mut app, labels.create_now);
        send(
            &mut app,
            [Msg::Live(Live::Editor(EditorEvent::Deployed(Err(
                Failure::Refused {
                    capacity: true,
                    message: "HTTP 409 GPU_UNAVAILABLE".into(),
                },
            ))))],
        );
        let template: runpod_cockpit::runpod::images::Template = serde_json::from_str(
            r#"{"id":"test-template","name":"Test Template","image":"test/image:latest","disk":20,
                "official":true,"verified":true,"category":"NVIDIA","serverless":false,
                "gpuCompatibility":{"incompatibleGpuTypeIds":[]},
                "stats":{"deployersLast30Days":1}}"#,
        )
        .unwrap();
        let form = app.live.editor.as_mut().unwrap();
        form.template = true;
        form.selected_image = Some(template);
        form.mount = Some("models".into());
        form.ssh = true;
        form.retry_wait = Some(Instant::now() + Duration::from_secs(30));

        for size in [Size::new(860., 640.), Size::new(1180., 820.)] {
            let case = format!("{language:?} {}x{}", size.width, size.height);
            for label in [
                labels.retry,
                labels.seconds,
                labels.end_retry,
                labels.create_now,
                labels.charges,
                "sample",
                "models → /workspace",
                labels.enable_ssh,
            ] {
                assert_text_visible(&app, size, label, &case);
            }
            let countdown = labels.profile_retry_wait.split("{attempt}").next().unwrap();
            for needle in [labels.no_capacity, countdown] {
                let target = find_text_containing(&app, size, needle, &case);
                assert_on_screen(&target, size, needle, &case);
            }
            let name = find_text_containing(&app, size, "sample", &case);
            let charges = find_text_containing(&app, size, labels.charges, &case);
            let span = charges.bounds().y + charges.bounds().height - name.bounds().y;
            assert!(
                span <= 250.5,
                "{case}: deploy review content needs scrolling ({span} px)"
            );
        }
    }
}
