    {
        let mut form = rstui::JsonForm::new(&serde_json::json!({
            "type":"object",
            "required":["budget","rooms"],
            "properties":{
                "budget":{"type":"number","minimum":0,"maximum":1,"default":0.5},
                "rooms":{"type":"array","items":{"enum":["support","oncall","build"]},"minItems":1},
                "notify":{"type":"boolean","default":false},
                "topic":{"type":"string","maxLength":80,"default":"Build queue"}
            }
        })).unwrap();
        assert!(form.validate().is_err());
        paint!(form.view());
        form.set(form.fields("rooms").unwrap().start+1,"true");
        assert!(form.validate().is_ok());
        paint!(form.view().compact(true));
    }
