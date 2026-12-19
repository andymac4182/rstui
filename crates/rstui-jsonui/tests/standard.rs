//! Core wire documents and actions, including the A2UI catalog's
//! Standard UI slot and handler conventions.
use rstui_core::{Buffer, Position, Rect};
use rstui_jsonui::{
    HitMap,
    standard::{ACTIVITY_TYPE, Change, Effect, Error, Status, SurfaceSet},
};
use serde_json::{Value, json};

fn form() -> Value {
    json!({
      "standardUI":"0.1","type":"surface.create","surfaceId":"ship",
      "options":{"syncData":"onAction"},
      "data":{"title":"Actual","items":[{"key":"p","city":"Perth","valid":false},{"key":"s","city":"Sydney","valid":true}]},
      "document":{"root":["headline","list"],"data":{"title":"Default","size":1},"components":{
        "headline":{"type":"Text","props":{"text":{"$bind":"/title"}}},
        "list":{"type":"Column","children":{"each":"/items","template":["city","send","hidden"],"as":"row"}},
        "city":{"type":"TextField","props":{"value":{"$bind":"city","twoWay":true},"label":"City"}},
        "hidden":{"type":"Button","visible":false,"handlers":{"press":[{"do":"open","url":"no"}]}},
        "caption":{"type":"Text","props":{"text":{"$bind":"city"}}},
        "send":{"type":"Button","checks":[{"$bind":"valid"},{"$call":"required","args":{"value":{"$bind":"city"}}}],
         "slots":{"child":["caption"]},"handlers":{"action":[
            {"do":"set","path":"submitted","value":true,"confirm":{"message":{"$bind":"city"}}},
            {"do":"if","cond":{"$bind":"submitted"},"ifTrue":[
               {"do":"emit","name":"submit","delivery":"message","userMessage":{"$bind":"city"},
                 "params":{"key":{"$bind":"key","item":"row"},"fixed":{"$literal":{"$bind":"invalid"}},"ok":{"$bind":"submitted"}}}
            ]}
         ]}}
      }}
    })
}

#[test]
fn repeated_controls_confirm_and_return_versioned_actions() {
    let mut set = SurfaceSet::new();
    assert_eq!(set.apply(&form()), Ok(Change::Changed));
    assert_eq!(set.apply(&form()), Err(Error::Duplicate));
    let s = set.get_mut("ship").unwrap();
    assert_eq!(s.data()["size"], 1);
    assert_eq!(s.data()["title"], "Actual");
    let first = s.project();
    assert_eq!(first.controls().len(), 4);
    let controls = first.controls();
    assert_eq!(controls[2].binding(), Some("/items/1/city"));
    assert!(!controls[1].enabled());
    assert!(matches!(
        s.plan(&first, controls[1].id(), None, "n", "t", false),
        Err(Error::Inactive)
    ));
    s.edit(&first, controls[2].id(), "Hobart".into()).unwrap();
    assert!(!s.current(&first));
    assert_eq!(s.data()["items"][0]["city"], "Perth");
    assert_eq!(s.data()["items"][1]["city"], "Hobart");
    assert_eq!(
        s.edit(&first, controls[2].id(), "Late".into()),
        Err(Error::Stale)
    );
    let projected = s.project();
    let area = Rect::new(5, 2, 400, 120);
    let mut buf = Buffer::empty(area);
    let mut hits = HitMap::new();
    hits.prepare(projected.tree());
    projected.tree().render(area, &mut buf, &mut hits);
    assert_eq!(hits.entries().len(), 3);
    let bounds = hits.entries().last().unwrap().area;
    let hit = hits.at(Position::new(bounds.x, bounds.y)).unwrap();
    assert_eq!(projected.control(hit).unwrap().scope(), "/items/1");
    let plan = s.plan(&projected, hit, None, "act", "time", false).unwrap();
    assert_eq!(plan.confirmations(), &[json!({"message":"Hobart"})]);
    assert_eq!(plan.data().unwrap()["items"][1]["submitted"], true);
    assert_eq!(s.commit(plan, false), Err(Error::Confirmation));
    assert!(s.data()["items"][1].get("submitted").is_none());

    let plan = s.plan(&projected, hit, None, "act", "time", false).unwrap();
    let late = s
        .plan(&projected, hit, None, "another", "time", true)
        .unwrap();
    let [Effect::Emit(full)] = late.effects() else {
        panic!("expected emit");
    };
    assert_eq!(full["data"]["items"][1]["submitted"], true);
    let effects = s.commit(plan, true).unwrap();
    assert_eq!(
        effects,
        [Effect::Emit(json!({
            "standardUI":"0.1","type":"action","actionId":"act","name":"submit","timestamp":"time","surfaceId":"ship",
            "componentId":"send","event":"action","delivery":"message","userMessage":"Hobart",
            "params":{"key":"s","fixed":{"$bind":"invalid"},"ok":true}
        }))]
    );
    assert_eq!(s.commit(late, true), Err(Error::Stale));
    assert_eq!(s.data()["items"][1]["submitted"], true);
}

#[test]
fn revisions_detect_gaps_full_snapshots_heal_them_and_invalid_updates_are_atomic() {
    let mut set = SurfaceSet::new();
    set.apply(&form()).unwrap();
    let first = set.get("ship").unwrap().project();
    for op in [
        json!({"standardUI":"0.2","type":"surface.delete","surfaceId":"ship"}),
        json!({"type":"surface.delete","surfaceId":"ship"}),
        json!({"standardUI":"0.1","type":"surface.update","surfaceId":"ship","patch":[],"merge":{}}),
        json!({"standardUI":"0.1","type":"surface.data","surfaceId":"ship","set":{"path":"","value":[]}}),
        json!({"standardUI":"0.1","type":"surface.data","surfaceId":"ship","patch":[{"op":"remove","path":""}]}),
        json!({"standardUI":"0.1","type":"surface.data","surfaceId":"ship","set":{"path":"/size/item","value":32}}),
        json!({"standardUI":"0.1","type":"surface.update","surfaceId":"ship","rev":2,"patch":[{"op":"replace","path":"/root","value":"no"},{"op":"remove","path":"/nope"}]}),
    ] {
        assert!(set.apply(&op).is_err(), "{op}");
        let s = set.get("ship").unwrap();
        assert!(s.current(&first));
        assert_eq!(s.document(), &form()["document"]);
        assert_eq!(s.revision(), 0);
    }
    let message = json!({"standardUI":"0.1","type":"surface.update","surfaceId":"ship","rev":3,"merge":{"components":{"hidden":null,"headline":{"props":{"text":"Updated"}}}}});
    assert_eq!(set.apply(&message), Ok(Change::Changed));
    let view = set.get("ship").unwrap().project();
    assert!(view.tree().to_plain().contains("Updated"));
    assert!(set.get("ship").unwrap().needs_snapshot());
    assert_eq!(set.apply(&message), Ok(Change::Unchanged));
    assert!(set.get("ship").unwrap().current(&view));
    let snapshot = json!({"standardUI":"0.1","type":"surface.update","surfaceId":"ship","rev":9,"document":form()["document"]});
    assert_eq!(set.apply(&snapshot), Ok(Change::Changed));
    assert!(!set.get("ship").unwrap().needs_snapshot());
}

#[test]
fn streaming_revert_preserves_local_writes_and_removes_uncommitted_surfaces() {
    let mut set = SurfaceSet::new();
    set.apply(&form()).unwrap();
    let cancel = json!({"standardUI":"0.1","type":"surface.status","surfaceId":"ship","status":"cancelled","revert":true});
    assert_eq!(set.apply(&cancel), Ok(Change::Removed));
    assert!(set.get("ship").is_none());
    set.apply(&form()).unwrap();
    for status in ["ready", "streaming"] {
        set.apply(&json!({"standardUI":"0.1","type":"surface.status","surfaceId":"ship","status":status,"progress":{"value":3,"total":10}})).unwrap();
    }
    assert_eq!(set.get("ship").unwrap().progress().unwrap()["value"], 3);
    set.apply(&json!({"standardUI":"0.1","type":"surface.data","surfaceId":"ship","set":{"path":"/title","value":"Transient"}})).unwrap();
    set.get_mut("ship")
        .unwrap()
        .write("/size", json!(4))
        .unwrap();
    set.apply(&json!({"standardUI":"0.1","type":"surface.update","surfaceId":"ship","patch":[{"op":"remove","path":"/root"}]})).unwrap();
    assert_eq!(set.apply(&cancel), Ok(Change::Reverted));
    let s = set.get_mut("ship").unwrap();
    assert_eq!(s.status(), Status::Cancelled);
    assert_eq!(s.data()["title"], "Actual");
    assert_eq!(s.data()["size"], 4);
    assert!(s.document().get("root").is_some());
    assert_eq!(s.write("/size", json!(2)), Err(Error::Ended));
    assert_eq!(set.apply(&cancel), Err(Error::Ended));
    assert_eq!(
        set.apply(&json!({"standardUI":"0.1","type":"surface.delete","surfaceId":"ship"})),
        Ok(Change::Removed)
    );
}

#[test]
fn routed_activity_snapshots_and_deltas_respect_boundaries_and_revert() {
    let mut set = SurfaceSet::new();
    let mut content = form();
    content["rev"] = 3.into();
    content["status"] = "ready".into();
    assert_eq!(
        set.snapshot("unrelated", &content, true),
        Err(Error::Unsupported)
    );
    set.snapshot(ACTIVITY_TYPE, &content, true).unwrap();
    let apply =
        |set: &mut SurfaceSet, ops: Value| set.activity_delta("ship", ops.as_array().unwrap());
    assert_eq!(
        apply(
            &mut set,
            json!([
                {"op":"replace","path":"/rev","value":5},
                {"op":"replace","path":"/document/components/headline/props/text","value":"New"}
            ])
        ),
        Ok(Change::Changed)
    );
    assert!(set.get("ship").unwrap().needs_snapshot());
    assert_eq!(
        set.snapshot(ACTIVITY_TYPE, &content, false),
        Ok(Change::Unchanged)
    );
    assert_eq!(
        apply(
            &mut set,
            json!([
                {"op":"replace","path":"/rev","value":6},
                {"op":"replace","path":"/document","value":content["document"]}
            ])
        ),
        Ok(Change::Changed)
    );
    assert!(!set.get("ship").unwrap().needs_snapshot());
    assert!(
        apply(
            &mut set,
            json!([
                {"op":"replace","path":"/data/size","value":42},
                {"op":"copy","from":"/document/root","path":"/data/x"}
            ])
        )
        .is_err()
    );
    assert_eq!(set.get("ship").unwrap().data()["size"], 1);
    apply(
        &mut set,
        json!([{"op":"replace","path":"/status","value":"streaming"}]),
    )
    .unwrap();
    apply(
        &mut set,
        json!([
            {"op":"move","from":"/data/items/0","path":"/data/items/-"},
            {"op":"add","path":"/data/n","value":true}
        ]),
    )
    .unwrap();
    let current = set.get_mut("ship").unwrap();
    assert_eq!(current.data()["items"][0]["city"], "Sydney");
    current.write("/title", json!("Local")).unwrap();
    let result = apply(
        &mut set,
        json!([
            {"op":"replace","path":"/status","value":"error"},
            {"op":"add","path":"/revert","value":true},
            {"op":"replace","path":"/data","value":{}},
            {"op":"replace","path":"/document","value":{}}
        ]),
    );
    assert_eq!(result, Ok(Change::Reverted));
    let s = set.get("ship").unwrap();
    assert_eq!(s.data()["items"][0]["city"], "Perth");
    assert_eq!(s.data()["title"], "Local");
    assert_eq!(s.data().get("n"), None);
    assert_eq!(
        apply(
            &mut set,
            json!([{"op":"replace","path":"/status","value":"closed"}])
        ),
        Ok(Change::Removed)
    );
    assert_eq!(set.iter().len(), 0);
}

#[test]
fn inert_missing_nodes_and_cycles_are_bounded() {
    let mut set = SurfaceSet::new();
    let content = json!({"standardUI":"0.1","surfaceId":"cycle","document":{
        "root":["absent","a"],"components":{"a":{"type":"Column","children":["a","a"]}}
    }});
    set.snapshot(ACTIVITY_TYPE, &content, true).unwrap();
    let view = set.get("cycle").unwrap().project();
    assert!(view.controls().is_empty());
    assert!(view.tree().to_plain().contains("Truncated"));
}

#[test]
fn inputs_bind_only_when_opted_in_and_handlers_run_in_order() {
    let mut set = SurfaceSet::new();
    let content = json!({"standardUI":"0.1","surfaceId":"controls",
        "data":{"flag":false,"amount":8,"tags":["a"],"history":[],"form":{"value":"B"}},
        "document":{"root":["flag","read","tags","amount","submit","fail"],"components":{
            "flag":{"type":"CheckBox","props":{"value":{"$bind":"/flag","twoWay":true}}},
            "read":{"type":"TextField","props":{"value":{"$bind":"/form/value"}}},
            "tags":{"type":"ChoicePicker","props":{"value":{"$bind":"/tags","twoWay":true},"variant":"multipleSelection",
                "options":[{"label":"Tag B","value":"b"}]}},
            "amount":{"type":"Slider","props":{"value":{"$bind":"/amount","twoWay":true},"step":4,"max":10}},
            "submit":{"type":"Button","props":{"label":"Save"},"handlers":{"press":[
                {"do":"push","path":"/history","value":{"$bind":"/form/value"},"clear":"/form/value"},
                {"do":"emit","name":"first","params":{"history":{"$bind":"/history"}}},
                {"do":"remove","path":"/history/0"},
                {"do":"emit","name":"second","delivery":"resume","outcome":"decline","interruptId":"i"},
                {"do":"refresh","query":"changes"},
                {"do":"open","url":"https://example.com"},
                {"do":"call","function":"convert","args":{"amount":{"$bind":"/amount"}},"into":"/price"}
            ]}},
            "fail":{"type":"Button","handlers":{"press":[
                {"do":"set","path":"/flag","value":false},
                {"do":"emit","delivery":"toolResult","name":"missing_id"}
            ]}}
        }}
    });
    set.snapshot(ACTIVITY_TYPE, &content, true).unwrap();
    let s = set.get_mut("controls").unwrap();
    let mut activate = |idx: usize| {
        let projected = s.project();
        let control = &projected.controls()[idx];
        let plan = s.plan(&projected, control.id(), None, "a1", "time", false)?;
        s.commit(plan, false)
    };
    activate(0).unwrap();
    assert_eq!(activate(1), Err(Error::Inactive));
    activate(2).unwrap();
    activate(4).unwrap();
    let effects = activate(5).unwrap();
    assert_eq!(activate(6), Err(Error::Malformed));
    assert_eq!(
        s.data(),
        &json!({"flag":true,"amount":10.0,"tags":["a","b"],"history":[],"form":{"value":""}})
    );
    let [
        Effect::Emit(first),
        Effect::Emit(second),
        Effect::Refresh(query),
        Effect::Open(url),
        Effect::Call { name, args, into },
    ] = &effects[..]
    else {
        panic!("unexpected actions")
    };
    assert_eq!(first["params"], json!({"history":["B"]}));
    assert_eq!(first["delivery"], "host");
    assert_eq!(second["interruptId"], "i");
    assert_eq!(second["outcome"], "decline");
    assert_ne!(first["actionId"], second["actionId"]);
    assert_eq!(query, "changes");
    assert_eq!(url, "https://example.com");
    assert_eq!(name, "convert");
    assert_eq!(args["amount"], 10.0);
    assert_eq!(into.as_deref(), Some("/price"));
}

#[test]
fn nested_named_templates_and_strict_visibility_keep_outer_item_context() {
    let mut set = SurfaceSet::new();
    set.snapshot(
        ACTIVITY_TYPE,
        &json!({"standardUI":"0.1","surfaceId":"clubs",
            "data":{"clubs":[{"name":"A","members":[1,2]},{"name":"B","members":[3]}]},
            "document":{"truthiness":"strict","root":["c","always"],"components":{
                "c":{"type":"List","children":{"each":"/clubs","as":"club","template":"m"}},
                "m":{"type":"Row","children":{"each":"members","template":"go"}},
                "always":{"type":"Button","visible":{"$literal":"false"}},
                "go":{"type":"Button","handlers":{"press":[{"do":"emit","name":"join","params":{
                    "club":{"$bind":"name","item":"club"},"member":{"$bind":"."}}}]}}
            }}
        }),
        true,
    )
    .unwrap();
    let s = set.get("clubs").unwrap();
    let view = s.project();
    assert_eq!(view.controls().len(), 3);
    let plan = s
        .plan(&view, view.controls()[2].id(), None, "id", "t", true)
        .unwrap();
    let [Effect::Emit(event)] = plan.effects() else {
        panic!()
    };
    assert_eq!(event["params"], json!({"club":"B","member":3}));
    assert!(event.get("data").is_none());
}

#[test]
fn tab_and_disclosure_choices_are_scoped_and_do_not_write_form_data() {
    let mut set = SurfaceSet::new();
    set.snapshot(
        ACTIVITY_TYPE,
        &json!({"standardUI":"0.1","surfaceId":"tabs",
            "data":{"items":["First","Second"]},"document":{"root":["all","info"],"components":{
                "all":{"type":"Column","children":{"each":"/items","template":"tab"}},
                "tab":{"type":"Tabs","props":{"tabs":[
                    {"title":"A","child":{"$child":"one"}},{"title":"B","child":{"$child":"two"}}
                ]}},
                "one":{"type":"Text","props":{"text":"Selected A"}},
                "two":{"type":"Text","props":{"text":"Selected B"}},
                "info":{"type":"Modal","slots":{"trigger":["caption"],"content":["extra"]}},
                "caption":{"type":"Text","props":{"text":"Inspect"}},
                "extra":{"type":"Text","props":{"text":"Description"}}
            }}
        }),
        true,
    )
    .unwrap();
    let s = set.get_mut("tabs").unwrap();
    for index in [3, 4] {
        let view = s.project();
        let action = s
            .plan(
                &view,
                view.controls()[index].id(),
                None,
                "local",
                "t",
                false,
            )
            .unwrap();
        assert!(s.commit(action, false).unwrap().is_empty());
    }
    let rendered = s.project().tree().to_plain();
    assert_eq!(rendered.matches("Selected A").count(), 1);
    assert_eq!(rendered.matches("Selected B").count(), 1);
    assert!(rendered.contains("Description"));
    assert_eq!(s.data(), &json!({"items":["First","Second"]}));
}
