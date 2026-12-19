//! Model paths and incremental updates are shared across UI adapters.
use rstui_jsonui::{
    jsonrender::{JsonRenderDoc, MixedStreamParser, SpecStreamCompiler, parse_patch_line},
    value::{DataModel, parse_pointer},
};
use serde_json::{Value, json};

#[test]
fn distinguishes_escapes_and_preserves_empty_and_unicode_fields() {
    let mut model = DataModel::from_root(json!({
        "":{"":"empty"},
        "~1":{"🇦🇺":1},
        "a/b":{"~key":["old"]},
        "~u":"literal"
    }));
    for (absolute, expected) in [
        ("//", json!("empty")),
        ("/~01/🇦🇺", json!(1)),
        ("/a~1b/~0key/0", json!("old")),
        ("/~u", json!("literal")),
    ] {
        assert_eq!(model.get(absolute), Some(&expected));
        *model.get_mut(absolute).unwrap() = json!(43);
        assert_eq!(model.get(absolute), Some(&json!(43)));
        model.remove(absolute);
        assert!(model.get(absolute).is_none());
    }
    assert_eq!(model.get_scoped("/absent", "/a~1b/~0key"), Some(&json!([])));
    assert_eq!(model.get_scoped("/a~1b", "~0key"), Some(&json!([])));
    assert_eq!(model.get_scoped("/a~1b", "."), model.get("/a~1b"));
    assert_eq!(model.get_mut("/no/such"), None);
    assert_eq!(
        parse_pointer("/a~1b/~01/a~0/~~1"),
        ["a/b", "~1", "a~", "~/"]
    );
    let long = "Δ/".repeat(300);
    let ptr = format!("/{}", long.replace('/', "~1"));
    model.set(&ptr, Value::Bool(true));
    assert_eq!(model.root()[&long], true);
    model.remove(&ptr);
    assert!(model.get(&ptr).is_none());
}

#[test]
fn streamed_patches_and_independent_edits_use_one_spec() {
    let mut doc = JsonRenderDoc::new();
    let one = r#"{"op":"add","path":"/root","value":"greeting"}"#;
    let direct = r#"{"op":"add","path":"/elements/greeting","value":{"type":"Text","props":{"text":"Hello"}}}"#;
    let last = r#"{"op":"replace","path":"/elements/greeting/props/text","value":"Hello 👋"}"#;
    assert!(doc.ingest_ref(&one[..9]).is_empty());
    doc.apply_spec_patch(&parse_patch_line(direct).unwrap());
    assert_eq!(doc.ingest_ref(&format!("{}\n{last}", &one[9..])).len(), 1);
    assert_eq!(doc.view().to_plain(), "Hello");
    doc.finish_stream();
    assert_eq!(doc.view().to_plain(), "Hello 👋");
    doc.finish_stream();
    assert_eq!(doc.view().to_plain(), "Hello 👋");
}

#[test]
fn arbitrary_splits_of_a_mixed_stream_preserve_incomplete_lines() {
    let line = r#"{"op":"add","path":"/root","value":"hello 🦀"}"#;
    let text = format!("Info\r\n```spec\n{line}\r\n```\nDone");
    let mut reference = MixedStreamParser::new();
    let mut expected = reference.push(&text);
    expected.extend(reference.finish());
    for (cut, _) in text.char_indices() {
        let mut parser = MixedStreamParser::new();
        let mut got = parser.push(&text[..cut]);
        got.extend(parser.push(&text[cut..]));
        got.extend(parser.finish());
        assert_eq!(got, expected);
    }
    let mut stream = SpecStreamCompiler::new();
    for c in line.chars() {
        assert!(stream.push_ref(c.encode_utf8(&mut [0; 4])).is_empty());
    }
    assert_eq!(stream.finish_ref().len(), 1);
    assert_eq!(stream.spec().root, "hello 🦀");
    assert!(stream.push_ref(&format!("{line}\n{line}\n")).is_empty());
}

#[test]
fn inserting_nested_fields_preserves_numeric_object_keys_and_rejects_array_gaps() {
    let mut model = DataModel::from_root(json!({"map":{"77":{"first":1},"other":2},"rows":[]}));
    assert!(model.try_set("/map/77/second", json!(3)));
    assert!(model.try_set("/map/78/first", json!(4)));
    assert!(model.try_set("/rows/0/fields/0", json!(5)));
    assert_eq!(
        model.root(),
        &json!({"map":{"77":{"first":1,"second":3},"78":{"first":4},"other":2},"rows":[{"fields":[5]}]})
    );
    let previous = model.clone();
    for path in [
        "/rows/9",
        "/rows/999999999/out",
        "/rows/text",
        "/missing/3/n",
        "/rows/1/2/a",
        &"/a".repeat(290),
    ] {
        assert!(!model.try_set(path, json!(29)), "{path}");
        assert_eq!(model, previous);
    }
}
