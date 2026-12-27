//! Render the README from real views with synthetic data and no live tasks.
use super::*;
use runpod_cockpit::runpod::catalog::{Cloud, Location, Offer, Stock};
use std::sync::Arc;

fn capture(app: &App, name: &str, height: f32) {
    let mut ui =
        iced_test::Simulator::with_size(Default::default(), Size::new(1180., height), app.view());
    let dir = tempfile::tempdir().unwrap();
    ui.snapshot(&app.design.theme())
        .unwrap()
        .matches_image(dir.path().join(name))
        .unwrap();
    let png = std::fs::read_dir(dir.path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    std::fs::create_dir_all("docs/images").unwrap();
    std::fs::copy(png, format!("docs/images/{name}.png")).unwrap();
}

#[test]
#[ignore = "regenerates documentation screenshots"]
fn render_readme() {
    let mut demo = App::demo();
    demo.change_language(Language::German);
    demo.design = Design::Aurora;
    demo.phase = 1.7;
    capture(&demo, "demo", 720.);

    let mut app = verified_app();
    app.change_language(Language::German);
    app.design = Design::Aurora;
    app.phase = 2.2;
    let pods = serde_json::from_value(serde_json::json!([
        {"id":"studio01","name":"ComfyUI · Studio","status":"RUNNING","gpu":{"id":"RTX 4090","count":1},"cost":0.59,"dataCenterId":"EU-RO-1","runtime":{"uptime":810},"ports":["8188/http"],"actions":["restart","stop","terminate"]},
        {"id":"inference02","name":"Ollama · Inference","status":"RUNNING","gpu":{"id":"RTX 3090","count":1},"cost":0.32,"dataCenterId":"EU-CZ-1","runtime":{"uptime":1700},"ports":["11434/http"],"actions":["restart","stop","terminate"]},
        {"id":"training03","name":"LoRA · Training","status":"EXITED","gpu":{"id":"A100 80 GB","count":1},"cost":1.39,"dataCenterId":"US-KS-2","actions":["start","terminate"]}
    ])).unwrap();
    let volumes = serde_json::from_value(serde_json::json!([
        {"id":"vol01","name":"Studio · Workflows","size":80,"type":"STANDARD","dataCenter":"EU-RO-1"},
        {"id":"vol02","name":"LLM · Models","size":150,"type":"STANDARD","dataCenter":"EU-CZ-1"},
        {"id":"vol03","name":"Training · Datasets","size":250,"type":"STANDARD","dataCenter":"US-KS-2"}
    ])).unwrap();
    send(
        &mut app,
        [
            Msg::Account(Event::Temporary),
            Msg::Account(Event::Loaded(Arc::new(Snapshot {
                pods: Ok(pods),
                volumes: Ok(volumes),
                balance: Ok(42.75),
            }))),
        ],
    );
    app.accounts.session.as_mut().unwrap().account.name = "Studio Berlin".into();
    capture(&app, "overview", 665.);
    app.live.tab = live::Tab::Gpus;
    app.live.finder.offers = Arc::new(
        [
            ("GeForce RTX 3090", 24, "EU-CZ-1", 0.32, Stock::High),
            ("GeForce RTX 4090", 24, "EU-RO-1", 0.59, Stock::High),
            ("RTX A6000", 48, "US-KS-2", 0.79, Stock::High),
            ("GeForce RTX 5090", 32, "EU-RO-1", 0.89, Stock::Medium),
            ("A100 PCIe", 80, "US-KS-2", 1.39, Stock::Medium),
            ("H100 SXM", 80, "EU-CZ-1", 2.69, Stock::Low),
        ]
        .into_iter()
        .map(|(name, memory, site, hourly, availability)| Offer {
            id: name.into(),
            name: name.into(),
            memory,
            count: 1,
            cloud: Cloud::Secure,
            hourly,
            location: Location {
                id: site.into(),
                name: site.into(),
                availability,
            },
        })
        .collect(),
    );
    capture(&app, "gpus", 760.);
}
