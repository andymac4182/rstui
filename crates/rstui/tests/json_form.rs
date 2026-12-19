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
