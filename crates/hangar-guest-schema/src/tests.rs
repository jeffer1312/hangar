use super::*;
use hangar_core::orq_codec::codec;
use serde_json::{Value, json};

#[test]
fn guest_forms_keep_coercions_defaults_and_field_order() {
    let value = validate(
        "NewGuest",
        &json!({"name":"Ana", "root":"pasta", "sees_owner":"yes", "ignored":1}),
    )
    .unwrap();
    assert_eq!(
        value,
        json!({"root":"pasta", "sees_owner":true, "name":"Ana"})
    );
    assert_eq!(
        guest_settings(&value).unwrap(),
        ("pasta".into(), true, true)
    );
    let error = validate("NewGuest", &json!({})).unwrap_err();
    assert_eq!(error.status, 422);
    assert_eq!(error.body["detail"][0]["loc"], json!(["body", "root"]));
    assert_eq!(error.body["detail"][1]["loc"], json!(["body", "name"]));
    assert_eq!(error.body["detail"][0]["type"], "missing");
}

#[test]
fn form_limits_and_nested_blob_locations_keep_the_public_contract() {
    for (name, input, field, kind) in [
        (
            "PreviewBody",
            json!({"port":0}),
            "port",
            "greater_than_equal",
        ),
        (
            "PreviewBody",
            json!({"port":65536}),
            "port",
            "less_than_equal",
        ),
        (
            "LoopCreate",
            json!({"goal":"g", "max_iters":101}),
            "max_iters",
            "less_than_equal",
        ),
        ("LoopRefine", json!({"goal":""}), "goal", "string_too_short"),
        (
            "LoopResolve",
            json!({"accept":"talvez"}),
            "accept",
            "bool_parsing",
        ),
        (
            "ThenLinkBody",
            json!({"target":3, "text":"t"}),
            "target",
            "string_type",
        ),
        (
            "PushSubscribeBody",
            json!({"subscription":null, "label":"a", "serverId":"s"}),
            "subscription",
            "dict_type",
        ),
    ] {
        let error = validate(name, &input).unwrap_err();
        assert_eq!(error.status, 422);
        assert_eq!(error.body["detail"][0]["loc"], json!(["body", field]));
        assert_eq!(error.body["detail"][0]["type"], kind);
    }
    let error = validate("SetupBody", &json!({"enc_blob":{"iv":"a", "data":"b"}})).unwrap_err();
    assert_eq!(
        error.body["detail"][0]["loc"],
        json!(["body", "enc_blob", "iv"])
    );
    assert_eq!(
        error.body["detail"][1]["loc"],
        json!(["body", "enc_blob", "data"])
    );
}

#[test]
fn credentials_and_setup_keep_base64_rules_and_user_normalization() {
    let blob = json!({"iv":"AAAAAAAAAAAAAAAA", "data":"AAAAAAAAAAAAAAAAAAAAAA=="});
    let body = json!({"user":" ana.example ", "salt":"AAAAAAAAAAAAAAAAAAAAAA==",
        "auth_hash":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=", "enc_blob":blob, "admin_blob":blob});
    assert_eq!(
        validate("GuestAccountBody", &body).unwrap()["user"],
        "ana.example"
    );
    assert_eq!(validate("SetupBody", &json!({})).unwrap(), json!({}));
    assert_eq!(validate("SetupBlob", &blob).unwrap(), blob);
    assert_eq!(base64_bytes("AB==").unwrap(), vec![0]);
    assert!(base64_bytes("A===").is_err());
    let error = validate("SetupBody", &json!({"user":"ana"})).unwrap_err();
    assert_eq!(error.body["detail"][0]["loc"], json!(["body"]));
    assert_eq!(error.body["detail"][0]["type"], "value_error");
}

#[test]
fn sync_schemas_keep_large_integers_and_ignore_only_allowed_extras() {
    let body =
        codec::loads(r#"{"enc_blob":{},"base_rev":9223372036854775808,"ignored":true}"#).unwrap();
    let normalized = validate("VaultPutBody", &body).unwrap();
    assert_eq!(normalized["base_rev"].to_string(), "9223372036854775808");
    assert!(normalized.get("ignored").is_none());
    assert_eq!(
        validate(
            "RegisterBody",
            &json!({"user":"", "salt":"", "auth_hash":"", "bootstrap":""})
        )
        .unwrap()["user"],
        ""
    );
    assert_eq!(
        validate(
            "LoginBody",
            &json!({"user":"", "auth_hash":"", "extra":true})
        )
        .unwrap(),
        json!({"user":"", "auth_hash":""})
    );
    let error = validate("PushQuietHoursBody", &json!({"extra":true})).unwrap_err();
    assert_eq!(error.body["detail"][0]["type"], "extra_forbidden");
}

#[test]
fn validation_keeps_unicode_markers_and_explicit_nulls() {
    let body = codec::loads(r#"{"root":"\ud800","name":"Ana"}"#).unwrap();
    let error = validate("NewGuest", &body).unwrap_err();
    assert_eq!(error.body["detail"][0]["type"], "string_unicode");
    assert!(codec::contains_surrogate(&error.body["detail"][0]["input"]));
    codec::discard(error.body);
    codec::discard(body);
    assert_eq!(
        validate("PushQuietHoursBody", &json!({"start":null})).unwrap(),
        json!({"start":null})
    );
    assert_eq!(
        validate("PreviewBody", &Value::Null).unwrap_err().body["detail"][0]["loc"],
        json!(["body"])
    );
    assert_eq!(
        forbid_extra(&json!({"allowed":1}), &["allowed"]).unwrap(),
        ()
    );
    assert_eq!(
        forbid_extra(&json!({"extra":1}), &[]).unwrap_err().body["detail"][0]["loc"],
        json!(["body", "extra"])
    );
}

mod external {
    use super::*;
    use proptest::prelude::*;

    fn document() -> impl Strategy<Value = Value> {
        prop_oneof![
            Just(Value::Null),
            any::<bool>().prop_map(Value::Bool),
            any::<i64>().prop_map(|n| json!(n)),
            ".{0,80}".prop_map(Value::String)
        ]
        .prop_recursive(4, 48, 8, |inner| {
            prop_oneof![
                proptest::collection::vec(inner.clone(), 0..8).prop_map(Value::Array),
                proptest::collection::vec(
                    (
                        prop_oneof![
                            Just("endpoint".to_owned()),
                            Just("subscription".to_owned()),
                            Just("muted".to_owned()),
                            Just("quiet_hours".to_owned()),
                            Just("label".to_owned()),
                            Just("locale".to_owned()),
                            ".{0,16}"
                        ],
                        inner
                    ),
                    0..8
                )
                .prop_map(|fields| Value::Object(fields.into_iter().collect()))
            ]
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 64, rng_seed: proptest::test_runner::RngSeed::Fixed(42), ..ProptestConfig::default() })]
        #[test]
        fn guest_push_external_documents_and_sidecars_never_panic(value in document()) {
            for schema in ["PushSubscribeBody", "PushMuteBody", "PushQuietHoursBody"] {
                match validate(schema, &value) {
                    Ok(normalized) => {
                        prop_assert!(normalized.is_object());
                        codec::discard(normalized);
                    }
                    Err(failure) => {
                        prop_assert_eq!(failure.status, 422);
                        prop_assert!(failure.body["detail"].is_array());
                        codec::discard(failure.body);
                    }
                }
            }
            codec::discard(value);
        }
    }
}
