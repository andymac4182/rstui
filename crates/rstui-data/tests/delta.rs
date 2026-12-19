//! Ordered edits, RFC 6902 examples, and rollback across the inline journal.
use rstui_data::delta::{self, Problem};
use serde_json::{Value, json};

fn patch(doc: &mut Value, batch: &Value) {
    delta::apply(doc, batch.as_array().unwrap()).unwrap();
}

#[test]
fn object_array_copy_move_and_append() {
    let mut doc = json!({"foo":["all","grass","cows","eat"],"x":{"y":1}});
    patch(
        &mut doc,
        &json!([
            {"op":"move","from":"/foo/1","path":"/foo/3"},
            {"op":"copy","from":"/x","path":"/foo/-"},
            {"op":"replace","path":"/x/y","value":true},
            {"op":"add","path":"/foo/1","value":null},
            {"op":"test","path":"/foo/5","value":{"y":1.0}},
            {"op":"remove","path":"/foo/1"},
            {"op":"add","path":"/x","value":[12,13]},
            {"op":"move","from":"/x","path":"/x"},
            {"op":"test","path":"/foo/3","value":"grass"}
        ]),
    );
    assert_eq!(
        doc,
        json!({"foo":["all","cows","eat","grass",{"y":1}],"x":[12,13]})
    );
}

#[test]
fn escaped_keys_empty_key_and_root() {
    let mut doc = json!({"":{"":2},"a/b":{"~1":3},"-":1,"01":2});
    assert_eq!(delta::read(&doc, "//"), Ok(&json!(2)));
    patch(
        &mut doc,
        &json!([
            {"op":"test","path":"/a~1b/~01","value":3},
            {"op":"move","from":"/-","path":"/01"},
            {"op":"copy","from":"/a~1b","path":"/"},
            {"op":"test","path":"/","value":{"~1":3}},
            {"op":"replace","path":"","value":{"":50}},
            {"op":"move","from":"/","path":""}
        ]),
    );
    assert_eq!(doc, 50);
    patch(&mut doc, &json!([{"op":"remove","path":""}]));
    assert!(doc.is_null());
    patch(&mut doc, &json!([{"op":"add","path":"","value":[]}]));
    assert_eq!(doc, json!([]));
}

#[test]
fn reject_invalid_pointer_missing_operands_and_conflicting_preconditions() {
    let original = json!({"a":["x","y"],"ab":null,"n":9007199254740993_u64});
    for (bad, problem) in [
        (
            json!({"op":"move","from":"/a","path":"/a/0"}),
            Problem::Descendant,
        ),
        (
            json!({"op":"move","from":"","path":"/a"}),
            Problem::Descendant,
        ),
        (
            json!({"op":"move","from":"/a/0","path":"/a/2"}),
            Problem::Missing,
        ),
        (
            json!({"op":"move","from":"/x","path":"/x"}),
            Problem::Missing,
        ),
        (
            json!({"op":"copy","from":"/a/0","path":"/no/child"}),
            Problem::Missing,
        ),
        (
            json!({"op":"replace","path":"/new","value":null}),
            Problem::Missing,
        ),
        (json!({"op":"remove","path":"/a/01"}), Problem::Pointer),
        (
            json!({"op":"test","path":"/a/+1","value":"y"}),
            Problem::Pointer,
        ),
        (json!({"op":"remove","path":"/a/-"}), Problem::Pointer),
        (json!({"op":"add","path":"a","value":1}), Problem::Pointer),
        (json!({"op":"add","path":"/~2","value":1}), Problem::Pointer),
        (json!({"op":"add","path":"/~","value":1}), Problem::Pointer),
        (
            json!({"op":"add","path":"/x".repeat(129),"value":1}),
            Problem::Limit,
        ),
        (json!({"op":"add","path":"/a"}), Problem::Operation),
        (json!({"op":"delete","path":"/a"}), Problem::Operation),
        (
            json!({"op":"test","path":"/n","value":9007199254740992.0}),
            Problem::Test,
        ),
        (
            json!({"op":"test","path":"/a/1","value":0.1}),
            Problem::Test,
        ),
    ] {
        let mut doc = original.clone();
        let err = delta::apply(
            &mut doc,
            &[json!({"op":"replace","path":"/ab","value":0}), bad],
        )
        .unwrap_err();
        assert_eq!((err.index, err.problem), (1, problem));
        assert_eq!(doc, original);
    }
    let mut doc = original;
    patch(&mut doc, &json!([{"op":"move","from":"/a","path":"/ab"}]));
    assert_eq!(doc["ab"], json!(["x", "y"]));
}

#[test]
fn undo_repeated_targets_and_mixed_array_edits_even_after_root_replacement() {
    let original = json!({"a":[0,1,2,3,4,5,6],"b":{"":123}});
    // Generate 1,000 sequences, alternating valid moves, appends, and
    // replacements. Fail after rewriting the whole document at the end.
    let mut seed = 1843_u32;
    for _ in 0..1000 {
        let mut ops = Vec::new();
        for i in 0..20 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let path = format!("/a/{}", (seed >> 16) % 7);
            ops.push(match seed % 6 {
                0 => json!({"op":"move","from":"/a/0","path":path}),
                1 => json!({"op":"copy","from":path,"path":"/a/-"}),
                2 => json!({"op":"replace","path":path,"value":seed}),
                3 => json!({"op":"add","path":"/b/","value":i}),
                4 => json!({"op":"add","path":path,"value":i}),
                _ => json!({"op":"add","path":"/b/c","value":i}),
            });
        }
        ops.push(json!({"op":"add","path":"","value":[1,2]}));
        ops.push(json!({"op":"remove","path":""}));
        ops.push(json!({"op":"test","path":"","value":true}));
        let mut doc = original.clone();
        let err = delta::apply(&mut doc, &ops).unwrap_err();
        assert_eq!(err.index, ops.len() - 1);
        assert_eq!(doc, original);
    }
}

#[test]
fn growing_copies_roll_back_before_exceeding_depth_or_growth_limits() {
    let mut value = json!({});
    let ops: Vec<_> = (0..129)
        .map(|_| json!({"op":"copy","from":"","path":"/child"}))
        .collect();
    let err = delta::apply(&mut value, &ops).unwrap_err();
    assert_eq!(err.problem, Problem::Limit);
    assert_eq!(value, json!({}));
    let mut value = json!([0]);
    let ops = vec![json!({"op":"copy","from":"","path":"/-"}); 32];
    let err = delta::apply(&mut value, &ops).unwrap_err();
    assert_eq!(err.problem, Problem::Limit);
    assert_eq!(value, json!([0]));
}

#[test]
fn conditional_save_rejects_stale_documents_and_rolls_back_the_local_copy() {
    use rstui_data::{DataError, Document, JsonFile, delta::TransactionError};
    let root = tempfile::tempdir().unwrap();
    let check = |store: Document| {
        let (old, revision) = store.load::<Value>().unwrap();
        assert!(old.is_none());
        let original = json!({"team":{"id":1},"rows":["a","b"]});
        let mut local = original.clone();
        let token = revision.save(&local).unwrap();
        let mut theirs = local.clone();
        let edits = [
            json!({"op":"test","path":"/team/id","value":1}),
            json!({"op":"remove","path":"/rows/0"}),
            json!({"op":"add","path":"/rows/-","value":"c"}),
            json!({"op":"replace","path":"/team/id","value":2}),
        ];
        let next = token.save_patch(&mut theirs, &edits).unwrap();
        assert_eq!(theirs, json!({"team":{"id":2},"rows":["b","c"]}));
        let stale = token.save_patch(&mut local, &edits);
        assert!(matches!(
            stale,
            Err(TransactionError::Commit(DataError::Conflict))
        ));
        assert_eq!(local, original);
        let invalid = next.save_patch(&mut theirs, &edits);
        assert!(matches!(invalid, Err(TransactionError::Patch(_))));
        let (saved, _) = store.load::<Value>().unwrap();
        assert_eq!(saved, Some(theirs));
        let (_, read_only) = store.read_only().load::<Value>().unwrap();
        assert!(matches!(
            read_only.save_patch(&mut local, &edits),
            Err(TransactionError::Commit(DataError::Io(_)))
        ));
        assert_eq!(local, original);
    };
    check(Document::json(JsonFile::new(
        root.path().join("team.json"),
        1,
    )));
    #[cfg(feature = "sqlite")]
    check(Document::sqlite(root.path().join("db"), "teams", "a", 1).unwrap());
}

#[test]
fn validators_see_combined_changes_once_and_can_decline_the_whole_batch() {
    use rstui_data::delta::TransactionError;
    let mut state = json!({"x":2,"y":5});
    let mut calls = 0;
    let edits = [
        json!({"op":"add","path":"/x","value":10}),
        json!({"op":"remove","path":"/y"}),
    ];
    let result = delta::transaction(&mut state, &edits, |candidate| {
        calls += 1;
        assert_eq!(candidate, &json!({"x":10}));
        Err::<(), _>("y is required")
    });
    assert!(matches!(
        result,
        Err(TransactionError::Commit("y is required"))
    ));
    assert_eq!(state, json!({"x":2,"y":5}));
    assert_eq!(calls, 1);
    delta::transaction(&mut state, &[json!({"op":"remove","path":"/z"})], |_| {
        calls += 1;
        Ok::<_, ()>(())
    })
    .unwrap_err();
    assert_eq!(calls, 1);
}

#[test]
fn move_undo_restores_ancestors_displaced_values_and_appends() {
    let before = json!({"a":{"x":{"nested":[1,2]},"b":2},"b":"old","list":[1,2],"-":3});
    for path in ["/a", "/a/b", "/b", "/list/0", "/list/-", "", "/-", "/new"] {
        let mut doc = before.clone();
        let operations = [json!({"op":"move","from":"/a/x","path":path})];
        let pointer = doc["a"]["x"]["nested"].as_array().unwrap().as_ptr();
        let result = delta::transaction(&mut doc, &operations, |changed| {
            let at = if path == "/list/-" { "/list/2" } else { path };
            let moved = delta::read(changed, at).unwrap();
            assert_eq!(moved["nested"].as_array().unwrap().as_ptr(), pointer);
            Err::<(), _>("declined")
        });
        assert!(matches!(result, Err(delta::TransactionError::Commit(_))));
        assert_eq!(doc, before, "{path}");
        assert_eq!(
            doc["a"]["x"]["nested"].as_array().unwrap().as_ptr(),
            pointer
        );
    }
}
