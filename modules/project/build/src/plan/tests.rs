use super::*;
use crate::tests::support as test_support;

#[test]
fn output_keeps_the_root_filename_when_overriding_a_dependency() {
    let mut loaded = test_support::fixture("Scriptname SKY", "sKy");
    test_support::add_declarations(&mut loaded, "api", test_support::declarations());
    let metadata = test_support::resolve(&loaded);
    let plan = project_plan(&loaded, &metadata).unwrap();
    let scripts = &plan.units[0].scripts;
    assert_eq!(scripts.len(), 1);
    assert_eq!(scripts[0].script, "sky");
    assert_eq!(scripts[0].artifact_path, "sKy.pex");
}

#[test]
fn target_flag_capacity_reserves_builtin_bits() {
    let loaded = test_support::fixture("Scriptname Sky", "Sky");
    let mut metadata = test_support::resolve(&loaded);
    metadata.user_flags = (0..30).map(|index| format!("Flag{index}").into()).collect();
    assert!(project_plan(&loaded, &metadata).is_ok());
    metadata.user_flags.push("OneMore".into());
    assert_eq!(
        project_plan(&loaded, &metadata),
        Err(PlanError::TooManyUserFlags {
            count: 31,
            maximum: 30
        })
    );
}
