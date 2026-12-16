use super::*;
use crate::tests::support as test_support;

#[test]
fn output_keeps_the_root_filename_when_overriding_a_dependency() {
    let mut loaded = test_support::fixture("Scriptname SKY", "sKy");
    test_support::add_declarations(&mut loaded, "api", test_support::declarations());
    let plan = project_plan(&test_support::resolve(&loaded)).unwrap();
    let scripts = &plan.units[0].scripts;
    assert_eq!(scripts.len(), 1);
    assert_eq!(scripts[0].script, "sky");
    assert_eq!(scripts[0].artifact_path, "sKy.pex");
}
