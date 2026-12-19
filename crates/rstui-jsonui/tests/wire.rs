//! Test messages against the rendered controls. No reliance on the
//! implementation's encoding for repeated control ids.
use rstui_core::{Buffer, Position, Rect};
use rstui_jsonui::{
    A2uiClientAction,
    a2ui::{SurfaceSet, Version, WireError, wire::ACTIVITY_TYPE},
    tree::HitMap,
};
use serde_json::{Value, json};

fn create() -> Value {
    json!({"version":"1.0","createSurface":{
        "surfaceId":"cars",
        "dataModel":{"cars":[{"name":"First","valid":false},{"name":"Second","valid":true}],
        "raw":{"@path":"/cars/0"},"note":"ok"},
        "components":[
            {"id":"root","component":"Column","children":{"componentId":"row","path":"/cars"}},
            {"id":"row","component":"Column","children":["name","ok","pick","send"]},
            {"id":"name","component":"TextField","value":{"@path":"name"}},
            {"id":"ok","component":"CheckBox","value":{"@path":"valid"}},
            {"id":"pick","component":"ChoicePicker","value":{"@path":"ids"},"options":[{"value":"x","label":"Tag"}]},
            {"id":"label","component":"Text","text":{"@path":"name"}},
            {"id":"send","component":"Button","child":"label",
                "@checks":[{"condition":{"@path":"valid"}},{"condition":{"@call":"required","args":{"value":{"@path":"name"}}}}],
                "action":{"event":{"name":"save","userMessage":{"@path":"name"},"wantResponse":true,"context":{
                    "name":{"@path":"name"},"@path":{"@path":"/raw"},"note":{"@path":"/note"}
                }}}}
        ]
    }})
}
fn update(id: &str, key: &str, value: Value) -> Value {
    let mut op = json!({"version":"1.0","updateDataModel":{"surfaceId":id,"path":key}});
    op["updateDataModel"]["value"] = value;
    op
}

#[test]
fn rendered_target_resolves_scoped_selection_checks_and_client_message() {
    let mut set = SurfaceSet::new();
    set.apply(&create()).unwrap();
    let surface = set.get_mut("cars").unwrap();
    let tree = surface.project();
    let area = Rect::new(4, 6, 400, 120);
    let mut buf = Buffer::empty(area);
    let mut hits = HitMap::new();
    hits.prepare(&tree);
    tree.render(area, &mut buf, &mut hits);
    let entries = hits.entries();
    assert_eq!(entries.len(), 7, "{entries:?}");
    let click = |index: usize| {
        let a = entries[index].area;
        hits.at(Position::new(a.x, a.y)).unwrap()
    };
    assert_eq!(
        surface.text_binding(click(0)).as_deref(),
        Some("/cars/0/name")
    );
    let second = surface.text_binding(click(3)).unwrap();
    assert_eq!(second, "/cars/1/name");
    assert_eq!(
        surface.action_for(click(4)),
        Some(A2uiClientAction::SetData {
            pointer: "/cars/1/valid".into(),
            value: json!(false)
        })
    );
    assert_eq!(
        surface.action_for(click(5)),
        Some(A2uiClientAction::SetData {
            pointer: "/cars/1/ids".into(),
            value: json!(["x"])
        })
    );
    assert!(surface.event_json(click(5), "time").is_none());
    assert!(
        hits.at(Position::new(4, 9)).is_none(),
        "disabled button must be skipped"
    );
    surface.model_mut().set(&second, json!("Edited"));
    let event = surface
        .event_json(click(6), "2026-12-19T12:12:12Z")
        .unwrap();
    assert_eq!(
        event,
        json!({"version":"1.0","action":{
            "surfaceId":"cars","sourceComponentId":"send","timestamp":"2026-12-19T12:12:12Z",
            "name":"save","userMessage":"Edited","context":{"name":"Edited","@path":{"@path":"/cars/0"},"note":"ok"}
        }})
    );
    assert_eq!(surface.model().get("/cars/0/name"), Some(&json!("First")));
    surface.model_mut().set(&second, json!(""));
    assert!(
        surface.action_for(click(6)).is_none(),
        "check changed since render"
    );
}

#[test]
fn batches_isolate_surfaces_and_roll_back_deletions_and_replacements() {
    let mut set = SurfaceSet::new();
    let start = json!({"version":"1.0","createSurface":{"surfaceId":"notes"}});
    let delete = json!({"version":"1.0","deleteSurface":{"surfaceId":"cars"}});
    let batch = json!({"a2ui_operations":[create(),start,update("notes","/a",json!(1))]});
    set.apply_activity(ACTIVITY_TYPE, &Value::from(batch.to_string()))
        .unwrap();
    assert_eq!(
        set.iter().map(|(k, _)| k).collect::<Vec<_>>(),
        ["cars", "notes"]
    );
    let broken =
        json!({"messages":[update("notes","/a",json!(2)),delete,update("cars","/x",json!(42))]});
    assert_eq!(
        set.apply_activity(ACTIVITY_TYPE, &broken),
        Err(WireError::MissingSurface)
    );
    assert_eq!(set.get("notes").unwrap().model().get("/a"), Some(&json!(1)));
    assert!(set.get("cars").unwrap().is_ready());
    set.apply(&update("cars", "/cars/0", Value::Null)).unwrap();
    assert_eq!(
        set.get("cars").unwrap().model().get("/cars/0/name"),
        Some(&json!("Second"))
    );
    set.apply_activity(ACTIVITY_TYPE, &json!([delete, create()]))
        .unwrap();
    assert_eq!(
        set.get("cars").unwrap().model().get("/cars/0/name"),
        Some(&json!("First"))
    );
    set.apply(&delete).unwrap();
    assert_eq!(set.len(), 1);
    set.apply(&json!({"version":"1.0","deleteSurface":{"surfaceId":"notes"}}))
        .unwrap();
    assert!(set.is_empty());
}

#[test]
fn legacy_named_root_and_omitted_delete_keep_original_version() {
    for version in [Version::V09, Version::V091, Version::V010] {
        let mut set = SurfaceSet::new();
        let v = version.as_str();
        let root = if version == Version::V010 {
            "root"
        } else {
            "greeting"
        };
        set.apply_activity(
            ACTIVITY_TYPE,
            &json!({"operations":[
              {"version":v,"createSurface":{"surfaceId":"view","catalogId":"basic","root":root}},
              {"version":v,"updateComponents":{"surfaceId":"view","components":[
                {"id":root,"component":"Button","child":"text","action":{"event":{"name":"open"}}},
                {"id":"text","component":"Text","text":{"path":"/label"}}
              ]}},
              {"version":v,"updateDataModel":{"surfaceId":"view","value":{"label":"Legacy"}}}
            ]}),
        )
        .unwrap();
        let view = set.get("view").unwrap();
        assert_eq!(view.root_id(), root);
        assert_eq!(view.version(), version);
        assert!(view.project().to_plain().contains("Legacy"));
        assert_eq!(view.event_json(root, "now").unwrap()["version"], v);
        set.apply(&json!({"version":v,"updateDataModel":{"surfaceId":"view","path":"/label"}}))
            .unwrap();
        assert!(set.get("view").unwrap().model().get("/label").is_none());
    }
}

#[test]
fn reject_ambiguous_or_unavailable_definitions_without_partial_update() {
    let mut set = SurfaceSet::new();
    set.apply(&create()).unwrap();
    for (value, err) in [
        (
            json!({"version":"1.0","createSurface":{"surfaceId":"cars","catalogId":"nope"}}),
            WireError::Catalog,
        ),
        (
            json!({"version":"v0.9","deleteSurface":{"surfaceId":"cars"}}),
            WireError::VersionMismatch,
        ),
        (
            json!({"version":"1.1","createSurface":{"surfaceId":"cars"}}),
            WireError::Version,
        ),
        (
            json!({"version":"1.0","updateDataModel":{"surfaceId":"cars","path":"/cars"}}),
            WireError::Malformed,
        ),
        (update("cars", "/cars/8", json!(0)), WireError::Path),
        (update("cars", "x", json!(0)), WireError::Path),
        (
            json!({"version":"1.0","callRendererFunction":{"surfaceId":"cars"}}),
            WireError::Unsupported,
        ),
        (
            json!({"version":"1.0","updateComponents":{"surfaceId":"cars","components":[
            {"id":"root","component":"Text"},{"id":"root","component":"Row"}]}}),
            WireError::Malformed,
        ),
        (
            json!({"version":"1.0","updateComponents":{"surfaceId":"cars","components":[
            {"id":"root","component":"Row"},{"id":"bad","component":"Text","@catalogId":"nope"}]}}),
            WireError::Catalog,
        ),
        (
            json!({"version":"1.0","updateComponents":{"surfaceId":"cars","components":[
            {"id":"root","component":"Text","text":{"path":"/a","@path":"/b"}}]}}),
            WireError::Malformed,
        ),
    ] {
        assert_eq!(set.apply(&value), Err(err), "{value}");
    }
    assert_eq!(
        set.apply_activity("unrelated", &create()),
        Err(WireError::Unsupported)
    );
    let surface = set.get("cars").unwrap();
    assert_eq!(surface.components()["root"].kind, "Column");
    assert_eq!(surface.model().get("/cars/0/name"), Some(&json!("First")));
}
