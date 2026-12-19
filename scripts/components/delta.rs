fn delta_updates() {
    use rstui_jsonui::delta;
    use serde_json::json;
    let mut state = json!({"groups":[{"items":vec!["owned";1000]},null],"a/b":{"~n":0},"values":(0..100_000).collect::<Vec<_>>()});
    let mut batch = [
        json!({"op":"test","path":"/values/50000","value":50000.0}),
        json!({"op":"replace","path":"/a~1b/~0n","value":1}),
        json!({"op":"move","from":"/values/99999","path":"/values/99998"}),
        json!({"op":"copy","from":"/values/0","path":"/values/-"}),
        json!({"op":"remove","path":"/values/100000"}),
        json!({"op":"move","from":"/values/99998","path":"/values/99999"}),
        json!({"op":"move","from":"/groups/0","path":"/groups/-"}),
        json!({"op":"move","from":"/groups/1","path":"/groups/0"}),
    ];
    let mut draw = |i: u64| {
        *batch[1].get_mut("value").unwrap() = i.into();
        delta::apply(&mut state, &batch).unwrap();
        assert_eq!(delta::read(&state, "/a~1b/~0n").unwrap().as_u64(), Some(i));
        *batch[1].get_mut("value").unwrap() = 42.into();
        assert!(delta::transaction(&mut state, &batch, |_| Err::<(), ()>(())).is_err());
        assert_eq!(delta::read(&state, "/a~1b/~0n").unwrap().as_u64(), Some(i));
        std::hint::black_box(&state);
    };
    draw(0);
    let start = snapshot();
    for i in 0..100 {
        draw(i);
    }
    check_allocations(start, "100k-value patch batch, commit and rollback");
}
