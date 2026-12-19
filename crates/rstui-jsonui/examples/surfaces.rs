//! Render a TanStack A2UI activity and resolve the second shipment's
//! action using the hit map. This runs offline without sending an event.
//! `cargo run -p rstui-jsonui --example surfaces`
use rstui_core::{Position, Terminal, TestBackend};
use rstui_jsonui::{
    HitMap,
    a2ui::{SurfaceSet, wire::ACTIVITY_TYPE},
};
use rstui_widgets::Block;
use serde_json::json;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut surfaces = SurfaceSet::new();
    let activity = json!({"a2ui_operations":[
        {"version":"1.0","createSurface":{
          "surfaceId":"dispatch",
          "components":[
            {"id":"root","component":"Column","children":{"componentId":"item","path":"/items"}},
            {"id":"item","component":"Column","children":["heading","send","rule"]},
            {"id":"heading","component":"Text","text":{"@path":"title"},"variant":"h2"},
            {"id":"send","component":"Button","child":"label","variant":"primary",
              "action":{"event":{"name":"dispatch","context":{"shipment":{"@path":"id"}}}}},
            {"id":"label","component":"Text","text":{"@path":"destination"}},
            {"id":"rule","component":"Divider"}
          ]}},
        {"version":"1.0","updateDataModel":{"surfaceId":"dispatch","path":"/items","value":[
          {"id":381,"title":"381    Awaiting pickup","destination":"Send to Hobart"},
          {"id":492,"title":"492    Awaiting pickup","destination":"Send to Perth"}
        ]}}
    ]});
    surfaces.apply_activity(ACTIVITY_TYPE, &activity)?;
    let surface = surfaces.get("dispatch").unwrap();
    let tree = surface.project();
    let mut hits = HitMap::new();
    hits.prepare(&tree);
    let mut terminal = Terminal::new(TestBackend::new(48, 8))?;
    terminal.draw(|frame| {
        let panel = Block::bordered().title_str(" Dispatch   /   2 shipments ");
        let inner = panel.inner(frame.area());
        frame.render_widget(panel, frame.area());
        tree.render(inner, frame.buffer_mut(), &mut hits);
    })?;
    print!("{}", terminal.backend());
    let second = hits.entries()[1].area;
    let id = hits.at(Position::new(second.x, second.y)).unwrap();
    let reply = surface.event_json(id, "2026-12-19T09:00:00Z").unwrap();
    assert_eq!(reply["action"]["context"]["shipment"], 492);
    println!("{}", serde_json::to_string_pretty(&reply)?);
    Ok(())
}
