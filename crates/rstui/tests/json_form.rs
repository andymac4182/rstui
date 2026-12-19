//! JSON schema projection, group validation, typed output and large windows.
#![cfg(feature = "data")]
use rstui::{
    data::json::{Value, json, to_value},
    prelude::*,
};

fn schema() -> Value {
    json!({
        "type":"object",
        "properties":{
            "notifications":{"type":"boolean","title":"Notify"},
            "budget":{"type":"number","minimum":0.1,"maximum":8.0,"default":2.5},
            "count":{"type":"integer","minimum":0,"maximum":10,"default":3},
            "name":{"type":"string","minLength":2,"maxLength":3},
            "room":{"type":"string","oneOf":[
                {"const":"eng","title":"Engineering"},
                {"const":"ops","title":"Operations"}
            ],"default":"ops"},
            "topics":{"type":"array","items":{"anyOf":[
                {"const":"dev","title":"Development"},
                {"const":"oncall","title":"On call"},
                {"const":"docs","title":"Documentation"}
            ]},"minItems":1,"maxItems":2},
            "optional":{"type":"string","enum":["yes","no"]}
        },"required":["notifications","topics","name"]
    })
}
fn filled() -> JsonForm {
    JsonForm::from_values(
        &schema(),
        &json!({
            "topics":["docs","dev"],"notifications":false,"name":"東京"
        }),
    )
    .unwrap()
}
fn id(form: &JsonForm, property: &str) -> u64 {
    form.fields(property).unwrap().start
}

#[test]
fn defaults_and_saved_answers_round_trip_by_wire_value() {
    let mut form = filled();
    assert_eq!(form.model().value(id(&form, "room")), Some("Operations"));
    let value = to_value(form.answers().unwrap()).unwrap();
    assert_eq!(
        value,
        json!({
            "budget":2.5, "count":3, "name":"東京", "room":"ops",
            "notifications":false, "topics":["dev","docs"]
        })
    );
    let mut restored = JsonForm::from_values(&schema(), &value).unwrap();
    assert_eq!(to_value(restored.answers().unwrap()).unwrap(), value);
    let room = id(&form, "room");
    assert!(form.focus(room));
    assert_eq!(form.key(KeyCode::Left), FormAction::Edited(room));
    assert_eq!(to_value(form.answers().unwrap()).unwrap()["room"], "eng");
    assert!(!form.set(room, "missing"));
    assert_eq!(form.model().selected(room), Some(0));
    form.reset();
    assert_eq!(form.model().selected(room), Some(1));
}

#[test]
fn explicit_false_is_valid_but_missing_is_not_an_answer() {
    let mut form = JsonForm::new(&json!({"type":"object","properties":{
        "yes":{"type":"boolean"},"no":{"type":"boolean"},"skip":{"type":"boolean"}
    },"required":["yes","no"]}))
    .unwrap();
    assert!(form.answers().is_err());
    form.set(id(&form, "no"), "No");
    form.set(id(&form, "yes"), "Yes");
    assert_eq!(
        to_value(form.answers().unwrap()).unwrap(),
        json!({"yes":true,"no":false})
    );
}

#[test]
fn group_limits_follow_any_checkbox_and_focus_the_first_bad_control() {
    let mut form = filled();
    let group = form.fields("topics").unwrap();
    let i = group.start;
    assert_eq!(group.end - group.start, 3);
    form.set(i + 1, "true");
    assert_eq!(
        form.key(KeyCode::Enter),
        FormAction::Blocked(SubmitBlocked::Invalid(i))
    );
    assert_eq!(form.model().state().focused(), Some(i));
    assert_eq!(
        form.model().state().field(i).unwrap().error(),
        Some("Choose fewer options")
    );
    form.set(i + 2, "false");
    assert!(form.validate().is_ok());
    form.set(i, "false");
    form.set(i + 1, "false");
    assert_eq!(form.validate(), Err(SubmitBlocked::Invalid(i)));
    assert_eq!(
        form.model().state().field(i).unwrap().error(),
        Some("Choose more options")
    );
    form.set(i + 2, "true");
    assert_eq!(
        to_value(form.answers().unwrap()).unwrap()["topics"],
        json!(["docs"])
    );
}

#[test]
fn invalid_numbers_and_unicode_limits_block_serialization() {
    let mut form = filled();
    for (key, bad, good) in [
        ("name", "é", "é日"),
        ("name", "日本語字", "日本語"),
        ("count", "3.2", "5"),
        ("count", "11", "10"),
        ("budget", "NaN", "0.1"),
        ("budget", "inf", "1.2"),
        ("budget", "1e100", "0.2"),
        ("budget", "0.09", "8"),
    ] {
        let field = id(&form, key);
        assert!(form.set(field, bad));
        assert_eq!(form.validate(), Err(SubmitBlocked::Invalid(field)));
        assert!(form.set(field, good));
        assert!(form.validate().is_ok());
    }
    assert_eq!(to_value(form.answers().unwrap()).unwrap()["budget"], 8.0);
}

#[test]
fn asynchronous_saves_keep_later_values_and_reject_stale_replies() {
    let mut form = filled();
    let name = id(&form, "name");
    form.set(name, "one");
    let (ticket, answers) = form.begin_submit().unwrap();
    assert_eq!(to_value(answers).unwrap()["name"], "one");
    form.set(name, "two");
    assert!(matches!(form.begin_submit(), Err(SubmitBlocked::Busy)));
    assert!(form.finish_submit(&ticket, Ok(())));
    assert!(form.model().state().dirty());
    assert!(!form.finish_submit(&ticket, Err("stale".into())));
    form.reset();
    assert_eq!(form.model().value(name), Some("one"));
    assert!(!form.model().state().dirty());
}

#[test]
fn unsupported_constraints_and_inconsistent_defaults_are_errors() {
    for property in [
        json!({"type":"integer","minimum":8,"maximum":4}),
        json!({"type":"number","default":"5"}),
        json!({"type":"string","maxLength":1,"default":"aa"}),
        json!({"type":"string","pattern":"^ok$"}),
        json!({"type":"string","oneOf":[{"const":"a","title":"T"},{"const":"b","title":"T"}]}),
        json!({"type":"string","enum":["one","one"]}),
        json!({"type":"string","enum":["one"],"oneOf":[{"const":"one"}]}),
        json!({"type":"array","items":{"type":"integer"}}),
        json!({"type":"array","items":{"enum":["A"]},"default":["B"]}),
        json!({"type":"array","items":{"enum":["A","B"]},"default":["A","A"]}),
        json!({"type":"boolean","default":1}),
        json!({"type":"object","properties":{}}),
    ] {
        assert!(
            matches!(JsonForm::new(&json!({"type":"object","properties":{"foo":property}})),
            Err(JsonFormError::Property{field,..}) if field=="foo"),
            "{property}"
        );
    }
    for required in [json!(["name", "name"]), json!(["unknown"]), json!("name")] {
        let mut invalid = schema();
        invalid["required"] = required;
        assert!(JsonForm::new(&invalid).is_err());
    }
    assert!(JsonForm::from_values(&schema(), &json!({"unknown":4})).is_err());
}

#[test]
fn large_choice_and_field_sets_reveal_and_hit_the_focused_item() {
    let mut fields = rstui::data::json::Map::new();
    for i in 0..10_000 {
        fields.insert(format!("field-{i:05}"), json!({"type":"string"}));
    }
    let options: Vec<_> = (0..10_000).map(|i| format!("label-{i:05}")).collect();
    fields.insert("last".into(), json!({"type":"string","enum":options}));
    let mut form = JsonForm::new(&json!({"type":"object","properties":fields})).unwrap();
    let last = id(&form, "last");
    assert!(form.focus(last));
    assert_eq!(form.key(KeyCode::End), FormAction::Edited(last));
    assert_eq!(form.model().selected(last), Some(9999));
    assert_eq!(form.key(KeyCode::Right), FormAction::Edited(last));
    assert_eq!(form.model().selected(last), Some(0));
    let area = Rect::new(8, 9, 400, 120);
    let mut buffer = Buffer::empty(area);
    let view = form.view();
    view.render(area, &mut buffer);
    assert_eq!(view.fields(area).count(), 60);
    let position = view.fields(area).last().unwrap().control.position();
    assert_eq!(view.hit_test(area, position), Some(last));
    assert_eq!(
        to_value(form.answers().unwrap()).unwrap(),
        json!({"last":"label-00000"})
    );
}

#[test]
fn required_and_optional_sections_round_trip_intact() {
    let schema = json!({"type":"object","properties":{
        "display":{"type":"object","properties":{
            "color":{"type":"string","default":"blue"},
            "wrap":{"type":"boolean","default":false}
        }},
        "server":{"type":"object","properties":{
            "port":{"type":"integer","minimum":1,"maximum":65535,"default":443},
            "secure":{"type":"boolean"},
            "tags":{"type":"array","items":{"enum":["a","b"]},"minItems":1},
            "remote":{"type":"object","properties":{"url":{"type":"string"}},"required":["url"]}
        },"required":["tags","secure"]},
        "empty":{"type":"object","properties":{"notes":{"type":"string"}},"default":{}}
    },"required":["display"]});
    let mut form = JsonForm::new(&schema).unwrap();
    let toggle = form.presence("/server").unwrap();
    let port = form.fields_at("/server/port").unwrap().start;
    let secure = form.fields_at("/server/secure").unwrap().start;
    let tags = form.fields_at("/server/tags").unwrap();
    let remote = form.presence("/server/remote").unwrap();
    let url = form.fields_at("/server/remote/url").unwrap().start;
    assert_eq!(tags.clone().count(), 2);
    assert_eq!(form.fields("server"), form.fields_at("/server"));
    assert_eq!(form.fields_at("/server").unwrap().start, toggle);
    assert_eq!(form.fields_at("/server").unwrap().count(), 7);
    assert_eq!(form.presence("/display"), None);
    assert_eq!(form.presence("/server/port"), None);
    assert!(!form.model().active(port));
    assert!(!form.focus(port));
    let defaults = json!({"display":{"color":"blue","wrap":false},"empty":{}});
    assert_eq!(to_value(form.answers().unwrap()).unwrap(), defaults);
    form.set(toggle, "true");
    assert!(form.model().active(port));
    assert_eq!(form.validate(), Err(SubmitBlocked::Invalid(secure)));
    form.set(secure, "No");
    assert_eq!(form.validate(), Err(SubmitBlocked::Invalid(tags.start)));
    form.set(tags.start + 1, "true");
    form.set(port, "8080");
    form.set(remote, "true");
    assert_eq!(form.validate(), Err(SubmitBlocked::Invalid(url)));
    form.set(url, "https://example.org");
    let result = to_value(form.answers().unwrap()).unwrap();
    assert_eq!(
        result["server"],
        json!({"port":8080,"secure":false,"tags":["b"],
        "remote":{"url":"https://example.org"}})
    );
    let mut restored = JsonForm::from_values(&schema, &result).unwrap();
    assert_eq!(to_value(restored.answers().unwrap()).unwrap(), result);
    form.set(port, "0");
    assert!(form.validate().is_err());
    form.set(toggle, "false");
    assert_eq!(to_value(form.answers().unwrap()).unwrap(), defaults);
    form.set(toggle, "true");
    assert_eq!(form.validate(), Err(SubmitBlocked::Invalid(port)));
    form.reset();
    assert_eq!(to_value(form.answers().unwrap()).unwrap(), defaults);
}

#[test]
fn json_pointers_are_strict_and_literal_names_remain_distinct() {
    let long = "a/~".repeat(90);
    let schema = json!({"type":"object","properties":{
        "a.b":{"type":"string","default":"literal"},
        "a":{"type":"object","properties":{"b":{"type":"string","default":"nested"}}},
        "a/b":{"type":"boolean"},
        "~1":{"type":"string"},
        "":{"type":"integer","title":"Empty key"},
        (long.as_str()):{"type":"string"}
    },"required":["a"]});
    let mut form = JsonForm::new(&schema).unwrap();
    assert_ne!(form.fields("a.b"), form.fields_at("/a/b"));
    assert_eq!(form.fields("a/b"), form.fields_at("/a~1b"));
    assert_eq!(form.fields("~1"), form.fields_at("/~01"));
    assert_eq!(form.fields(""), form.fields_at("/"));
    assert_eq!(form.fields_at("").unwrap().count(), 6);
    assert_eq!(
        form.fields(&long),
        form.fields_at(&format!("/{}", "a~1~0".repeat(90)))
    );
    for path in [
        "a/b", "/a/../b", "/a/b/", "/bad~", "/~2", "/a~", "/a//b", "/a/~b",
    ] {
        assert_eq!(form.fields_at(path), None, "{path}");
    }
    assert_eq!(
        to_value(form.answers().unwrap()).unwrap(),
        json!({"a":{"b":"nested"},"a.b":"literal"})
    );
}

#[test]
fn restoring_an_omitted_section_or_scalar_does_not_reapply_its_default() {
    let schema = json!({"type":"object","properties":{
        "routing":{"type":"object","properties":{
            "mode":{"type":"string","default":"manual"},
            "limit":{"type":"integer","default":5}
        },"required":["mode"],"default":{"mode":"auto"}},
        "alias":{"type":"string","default":"demo"},
        "enabled":{"type":"boolean","default":true},
        "group":{"type":"object","properties":{"comment":{"type":"string"}}}
    },"required":["enabled","group"]});
    let mut form = JsonForm::new(&schema).unwrap();
    let toggle = form.presence("/routing").unwrap();
    let id = form.fields("alias").unwrap().start;
    let limit = form.fields_at("/routing/limit").unwrap().start;
    let defaults =
        json!({"routing":{"mode":"auto","limit":5},"alias":"demo","enabled":true,"group":{}});
    assert_eq!(to_value(form.answers().unwrap()).unwrap(), defaults);
    form.set(toggle, "false");
    form.set(id, "");
    let saved = to_value(form.answers().unwrap()).unwrap();
    assert_eq!(saved, json!({"enabled":true,"group":{}}));
    let mut partial = JsonForm::from_values(&schema, &saved).unwrap();
    assert_eq!(to_value(partial.answers().unwrap()).unwrap(), defaults);
    let mut restored = JsonForm::restore(&schema, &saved).unwrap();
    assert_eq!(to_value(restored.answers().unwrap()).unwrap(), saved);
    restored.set(toggle, "true");
    restored.set(limit, "");
    let next = to_value(restored.answers().unwrap()).unwrap();
    assert_eq!(next["routing"], json!({"mode":"manual"}));
    let mut nested = JsonForm::restore(&schema, &next).unwrap();
    assert_eq!(to_value(nested.answers().unwrap()).unwrap(), next);
    let mut added = JsonForm::restore(&schema, &json!({"group":{}})).unwrap();
    assert_eq!(to_value(added.answers().unwrap()).unwrap(), saved);
}

#[test]
fn incompatible_nested_answers_report_escaped_locations_without_values() {
    let schema = json!({"type":"object","properties":{
        "a/b":{"type":"object","properties":{
            "~":{"type":"object","properties":{"port":{"type":"integer","minimum":1,"maximum":99}}}
        }}
    }});
    let err = JsonForm::from_values(&schema, &json!({"a/b":{"~":{"port":"private"}}}))
        .err()
        .unwrap();
    assert!(matches!(&err,JsonFormError::Property{field,..} if field=="/a~1b/~0/port"));
    assert!(!format!("{err:?} {err}").contains("private"));
    for bad in [
        json!({"a/b":{"~":{"unknown":1}}}),
        json!({"a/b":{"~":[]}}),
        json!({"a/b":{"~":{"port":100}}}),
        json!({"a/b":false}),
        json!({"a/b":null}),
    ] {
        assert!(JsonForm::restore(&schema, &bad).is_err());
    }
}

#[test]
fn bounded_object_depth_and_total_control_limits() {
    let mut field = json!({"type":"string","default":"ok"});
    for _ in 0..=32 {
        field = json!({"type":"object","properties":{"next":field},"required":["next"]});
    }
    let mut form = JsonForm::new(&field).unwrap();
    assert_eq!(form.fields_at(&"/next".repeat(33)), Some(1..2));
    let answer = to_value(form.answers().unwrap()).unwrap();
    assert_eq!(answer.pointer(&"/next".repeat(33)).unwrap(), "ok");
    let extra = json!({"type":"object","properties":{"too":field}});
    assert!(JsonForm::new(&extra).is_err());

    let options: Vec<_> = (0..65_536).map(|n| n.to_string()).collect();
    let wide = json!({"type":"object","properties":{"toggle":{"type":"object",
        "properties":{"values":{"type":"array","items":{"enum":options}}}}}});
    assert!(matches!(
        JsonForm::new(&wide),
        Err(JsonFormError::Property {
            reason: "exceeds the control limit",
            ..
        })
    ));
}
