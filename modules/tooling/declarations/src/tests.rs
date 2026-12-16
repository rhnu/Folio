use super::*;

const OPTIONS: GenerationOptions<'static> = GenerationOptions {
    source: "fixture",
    dialect: PapyrusDialect::Skyrim,
};

#[test]
fn staged_folders_preserve_source_paths_without_qualifying_names() {
    let input = SourceInput {
        path: "vendor/SDK/API.psc",
        text: "ScriptName Api\nActor[] Function FindActors() Native Global\n",
    };
    let bundle = generate(OPTIONS, &[input]).unwrap();
    assert_eq!(bundle.profile, OPTIONS.dialect.declaration_profile());
    let api = &bundle.scripts[0];
    assert_eq!(api.name, "Api");
    assert_eq!(api.source.as_ref().unwrap().path, input.path);
    assert_eq!(api.members[0].ty(), Some("Actor[]"));
    assert!(api.members[0].is_native() && api.members[0].is_global());
    let duplicate = SourceInput {
        path: "other/Api.psc",
        text: "ScriptName API\n",
    };
    assert!(generate(OPTIONS, &[input, duplicate]).is_err());
}

#[test]
fn native_accessors_preserve_independent_read_and_write_permissions() {
    let bundle = generate(
        OPTIONS,
        &[SourceInput {
            path: "Demo.psc",
            text: "ScriptName Demo\nInt Property Count\nInt Function Get() Native\nEndProperty\nInt Property Update\nFunction Set(Int value) Native\nEndProperty\n",
        }],
    )
    .unwrap();
    let members = &bundle.scripts[0].members;
    assert!(members[0].is_readable() && !members[0].is_writable());
    assert!(!members[1].is_readable() && members[1].is_writable());
}

#[test]
fn generation_preserves_full_width_mask_literals() {
    let bundle = generate(OPTIONS, &[SourceInput {
        path: "Masks.psc",
        text: "ScriptName Masks\nInt Property HighBit = 0x80000000 AutoReadOnly\nFunction Take(Int mask = 0xFFFFFFFF) Native\n",
    }]).unwrap();
    let members = &bundle.scripts[0].members;
    assert_eq!(members[0].initial_literal(), Some("0x80000000"));
    assert_eq!(
        members[1].parameters()[0].default,
        ParameterDefault::Literal("0xFFFFFFFF".into())
    );
}

#[test]
fn generation_preserves_nontrailing_defaults_and_required_parameters() {
    let bundle = generate(OPTIONS, &[SourceInput {
        path: "Demo.psc",
        text: "ScriptName Demo\nFunction Travel(Int destination = -1, Demo driver) Native\nEvent Arrived(Int destination = -1, Demo driver)\nEndEvent\nState Busy\nFunction Travel(Int destination = -1, Demo driver)\nEndFunction\nEndState\n",
    }]).unwrap();
    let script = &bundle.scripts[0];
    assert_eq!(script.members.len(), 2);
    assert_eq!(script.states[0].members.len(), 1);
    for member in script.members.iter().chain(&script.states[0].members) {
        let parameters = member.parameters();
        assert_eq!(parameters.len(), 2);
        assert_eq!(parameters[0].name, "destination");
        assert_eq!(
            parameters[0].default,
            ParameterDefault::Literal("-1".into())
        );
        assert_eq!(parameters[1].name, "driver");
        assert_eq!(parameters[1].default, ParameterDefault::Required);
    }
}

#[test]
fn declaration_generation_rejects_invalid_headers_and_constants() {
    for text in [
        "Scriptname Demo\nInt Property P\nString Function Get(Int x)\nEndFunction\nEndProperty\n",
        "Scriptname Demo\nInt Property P\nEndProperty\n",
        "Scriptname Demo\nFunction F(Int a = 2147483648) Native\n",
        "Scriptname Demo\nInt value = 1 + 2\n",
        "Scriptname Demo\nInt Property P AutoReadOnly\n",
    ] {
        assert!(
            generate(
                OPTIONS,
                &[SourceInput {
                    path: "Demo.psc",
                    text,
                }]
            )
            .is_err(),
            "accepted invalid declaration: {text}"
        );
    }
}

#[test]
fn declaration_generation_normalizes_signed_constants_without_compiling_bodies() {
    let bundle = generate(OPTIONS, &[SourceInput {
        path: "Demo.psc",
        text: "Scriptname Demo\nInt value = - 0x10\nFunction F()\n MissingRuntimeApi()\nEndFunction\n",
    }]).unwrap();
    let MemberData::Variable {
        initial_literal, ..
    } = &bundle.scripts[0].members[0].data
    else {
        panic!("expected variable");
    };
    assert_eq!(initial_literal.as_deref(), Some("-0x10"));
}

#[path = "../tests/generation.rs"]
mod generation;
#[path = "../tests/pex.rs"]
mod pex;

#[test]
fn generation_keeps_docs_for_scripts_and_members() {
    let bundle = generate(OPTIONS, &[SourceInput {
        path: "Demo.psc",
        text: "ScriptName Demo\n{ Script docs }\nInt Property Value Auto\n{ Property docs }\nFunction Run() Native\n{ Callable docs }\nAuto State Busy\n; State section\nEvent OnInit()\n{ Event docs }\nEndEvent\nEndState\n",
    }]).unwrap();
    let script = &bundle.scripts[0];
    assert_eq!(script.documentation.as_deref(), Some("Script docs"));
    assert_eq!(
        script.members[0].documentation.as_deref(),
        Some("Property docs")
    );
    assert_eq!(
        script.members[1].documentation.as_deref(),
        Some("Callable docs")
    );
    assert_eq!(
        script.states[0].members[0].documentation.as_deref(),
        Some("Event docs")
    );
}
