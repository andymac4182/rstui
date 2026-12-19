//! Render a Standard UI activity, process a local checkbox, and preview
//! the resulting message. No network or provider is needed.
//! `cargo run -p rstui-jsonui --example standard_ui`
use rstui_core::{Terminal, TestBackend};
use rstui_jsonui::{
    HitMap,
    standard::{ACTIVITY_TYPE, Effect, SurfaceSet},
};
use rstui_widgets::Block;
use serde_json::json;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut session = SurfaceSet::new();
    session.snapshot(ACTIVITY_TYPE,&json!({
        "standardUI":"0.1","surfaceId":"reports","status":"ready",
        "data":{"weekly":false,"name":"Engineering","sent":0},
        "document":{"root":"group","components":{
            "group":{"type":"Column","children":["name","weekly","save"]},
            "name":{"type":"Text","props":{"text":{"$bind":"/name"},"variant":"h2"}},
            "weekly":{"type":"CheckBox","props":{"label":"Weekly summary","value":{"$bind":"/weekly","twoWay":true}}},
            "save":{"type":"Button","props":{"label":"Update preferences","variant":"primary"},
                "handlers":{"press":[{"do":"emit","delivery":"message","name":"save",
                "params":{"enabled":{"$bind":"/weekly"},"team":{"$bind":"/name"}}}]}}
        }}
    }),true)?;
    session.activity_delta(
        "reports",
        &[json!({"op":"replace","path":"/data/name","value":"Engineering    /    Reports"})],
    )?;
    let surface = session.get_mut("reports").unwrap();
    let mut hits = HitMap::new();
    let mut terminal = Terminal::new(TestBackend::new(48, 5))?;
    for index in 0..2 {
        let mut view = surface.project();
        let focused = view.controls()[index].id().to_owned();
        view.set_focus(Some(&focused));
        hits.prepare(view.tree());
        terminal.draw(|frame| {
            let block = Block::bordered().title_str(" Notifications ");
            let area = block.inner(frame.area());
            frame.render_widget(block, frame.area());
            view.tree().render(area, frame.buffer_mut(), &mut hits);
        })?;
        let target = &hits.entries()[index].id;
        let plan = surface.plan(&view, target, None, "save-1", "2026-12-19T10:00:00Z", false)?;
        for effect in surface.commit(plan, false)? {
            if let Effect::Emit(action) = effect {
                print!("{}", terminal.backend());
                println!("{}", serde_json::to_string_pretty(&action)?);
                assert_eq!(action["params"]["enabled"], true);
                assert!(action.get("data").is_none());
            }
        }
    }
    Ok(())
}
