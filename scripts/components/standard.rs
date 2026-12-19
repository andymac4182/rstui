fn standard_updates() {
    use rstui_core::{Buffer, Rect};
    use rstui_jsonui::{
        HitMap,
        standard::{ACTIVITY_TYPE, SurfaceSet},
    };
    use rstui_widgets::RenderCache;
    use serde_json::json;
    let mut surfaces = SurfaceSet::new();
    let items = (0..1000)
        .map(|i| json!({"city":format!("Office {i}"),"enabled":i%2==0}))
        .collect::<Vec<_>>();
    surfaces.snapshot(ACTIVITY_TYPE,&json!({
        "standardUI":"0.1","surfaceId":"offices","status":"ready",
        "data":{"items":items},
        "document":{"root":"group","components":{
            "group":{"type":"Scroll","children":{"each":"/items","template":"switch"}},
            "switch":{"type":"CheckBox","props":{"label":{"$bind":"city"},"value":{"$bind":"enabled","twoWay":true}}}
        }}
    }),true).unwrap();
    surfaces
        .snapshot(
            ACTIVITY_TYPE,
            &json!({"standardUI":"0.1","surfaceId":"metrics","data":{"scroll":0}}),
            true,
        )
        .unwrap();
    let mut op = json!({"op":"replace","path":"/data/scroll","value":0});
    let mut view = surfaces.get("offices").unwrap().project();
    let mut hits = HitMap::new();
    hits.prepare(view.tree());
    let mut cache = RenderCache::new();
    let area = Rect::new(0, 0, 400, 120);
    let mut buf = Buffer::empty(area);
    let mut draw = |offset: u16| {
        *op.get_mut("value").unwrap() = offset.into();
        surfaces
            .activity_delta("metrics", std::slice::from_ref(&op))
            .unwrap();
        assert!(surfaces.get("offices").unwrap().current(&view));
        let selected = hits.entries().first().map(|hit| hit.id.as_str());
        view.set_focus(selected);
        view.scroll_to(offset);
        hits.clear();
        buf.reset();
        cache.scope(|| view.tree().render(area, &mut buf, &mut hits));
        assert_eq!(hits.entries().len(), 120);
        assert!(
            view.control(&hits.entries()[0].id)
                .unwrap()
                .binding()
                .is_some()
        );
        std::hint::black_box((&surfaces, &buf, hits.entries()));
    };
    draw(0);
    draw(1);
    let start = snapshot();
    for i in 0..100 {
        draw(i * 8);
    }
    check_allocations(start, "standard UI scroll, focus and activity data delta");
}
