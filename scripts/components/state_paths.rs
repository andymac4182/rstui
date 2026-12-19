fn state_paths_updates() {
    use rstui_jsonui::{
        jsonrender::{ResolvedAction, SpecStreamCompiler, apply_action},
        value::DataModel,
    };
    use serde_json::{Value, json};
    let mut model = DataModel::from_root(json!({
        "names":{"a/b":{"~key":0}},
        "history":(0..10000).collect::<Vec<_>>()
    }));
    let action = |name: &str, params: Value| ResolvedAction {
        action: name.to_owned(),
        params: params.as_object().unwrap().clone(),
        confirm: None,
        on_success: None,
        on_error: None,
    };
    let push = action("pushState", json!({"statePath":"/history","value":42}));
    let pop = action("removeState", json!({"statePath":"/history","index":10000}));
    let mut stream = SpecStreamCompiler::new();
    let duplicate = "{\"op\":\"add\",\"path\":\"/root\",\"value\":\"x\"}\n";
    assert_eq!(stream.push(duplicate).len(), 1);
    let mut id = 0;
    let mut apply = |i: u64| {
        model.set("/names/a~1b/~0key", Value::from(i));
        assert_eq!(
            model
                .get_scoped("/names/a~1b", "~0key")
                .and_then(Value::as_u64),
            Some(i)
        );
        let _ = apply_action(&push, &mut model, &mut id);
        assert_eq!(
            model.get("/history/10000").and_then(Value::as_u64),
            Some(42)
        );
        let _ = apply_action(&pop, &mut model, &mut id);
        assert_eq!(model.get("/history/10000"), None);
        for fragment in duplicate.as_bytes().chunks(5) {
            assert!(
                stream
                    .push(std::str::from_utf8(fragment).unwrap())
                    .is_empty()
            );
        }
    };
    apply(0);
    let start = snapshot();
    for i in 0..1000 {
        apply(i);
    }
    check_allocations(
        start,
        "escaped state paths, 10k-item push and remove, duplicate patch fragments",
    );
}
