fn wire_updates() {
    use rstui_core::{Buffer, Rect};
    use rstui_jsonui::{
        a2ui::{SurfaceSet, wire::ACTIVITY_TYPE},
        tree::{HitMap, UiNode},
    };
    use rstui_widgets::RenderCache;
    use serde_json::json;
    let mut set = SurfaceSet::new();
    let rows = (0..1000)
        .map(|i| json!({"title":format!("Invoice {i}"),"ok":i%2==0}))
        .collect::<Vec<_>>();
    set.apply(&json!({"version":"1.0","createSurface":{
        "surfaceId":"invoices",
        "components":[
            {"id":"root","component":"Column","children":{"componentId":"ok","path":"/items"}},
            {"id":"ok","component":"CheckBox","label":{"@path":"title"},"value":{"@path":"ok"}}
        ],"dataModel":{"items":rows,"cursor":0}
    }}))
    .unwrap();
    let mut op = json!({"version":"1.0","updateDataModel":{"surfaceId":"invoices","path":"/cursor","value":0}});
    let mut tree = UiNode::Scroll {
        offset: 0,
        child: Box::new(set.get("invoices").unwrap().project()),
    };
    let mut hits = HitMap::new();
    hits.prepare(&tree);
    let mut cache = RenderCache::new();
    let area = Rect::new(0, 0, 400, 120);
    let mut buf = Buffer::empty(area);
    let mut draw = |offset: u16| {
        *op.get_mut("updateDataModel")
            .unwrap()
            .get_mut("value")
            .unwrap() = offset.into();
        set.apply_activity(ACTIVITY_TYPE, &op).unwrap();
        if let UiNode::Scroll { offset: o, .. } = &mut tree {
            *o = offset;
        }
        hits.clear();
        buf.reset();
        cache.scope(|| tree.render(area, &mut buf, &mut hits));
        assert_eq!(hits.entries().len(), 120);
        std::hint::black_box((&buf, hits.entries(), &set));
    };
    draw(0);
    draw(568);
    let start = snapshot();
    for i in 0..100 {
        draw(i * 8);
    }
    check_allocations(
        start,
        "versioned data updates and scrolling through 1k bound checkboxes",
    );
}
