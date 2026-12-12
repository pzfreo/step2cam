//! A position tolerance whose feature and datums are cut in different setups
//! (setup.tolerance_across_setups, #184), on the plate: ⌀0.05 on its ⌀8 hole and ⌀0.6 on its six
//! ⌀6.6 holes, both to datums A B C (A the top face 2, B face 1 at −Y, C face 0 at −X); and on the synthetic stepped plate.
mod common;
use common::*;
use serde_json::{Value, json};

const RULE: &str = "setup.tolerance_across_setups@";

/// The check's outcomes, in order.
fn checked(plan: &Value) -> Vec<(String, String)> {
    plan["decisions"].as_array().unwrap().iter()
        .filter(|d| d["rule"].as_str().is_some_and(|r| r.starts_with(RULE)) && d.get("superseded_by").is_none())
        .map(|d| (d["outcome"].as_str().unwrap().to_string(), d["says"].as_str().unwrap().to_string())).collect()
}

/// The plate with datum A moved to its bottom face (face 4).
fn bottom_datum() -> Value {
    let mut analysis = fixture("plate.analysis.json");
    for item in analysis["existing"].as_array_mut().unwrap() {
        if item["kind"] == "datum" && item["type"] == "A" { item["faces"] = json!([4]); }
    }
    analysis
}

fn ordinary(analysis: &Value, library: &Value) -> Value {
    finished(&capp::plan::plan(analysis, Some(&fixture("plate.mesh.json")), &Default::default()).unwrap(), library)
}

fn valid(plan: &Value) {
    let validator = jsonschema::validator_for(&fixture_path_json("schemas/plan-1.schema.json")).unwrap();
    assert!(validator.is_valid(plan), "{:?}", validator.iter_errors(plan).map(|e| e.to_string()).collect::<Vec<_>>());
}

fn fixture_path_json(path: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(path)).unwrap()).unwrap()
}

#[test]
fn features_cut_with_their_datums_in_one_setup_are_checked() {
    let plan = ordinary(&fixture("plate.analysis.json"), &example_tools());
    assert_eq!(checked(&plan), [
        ("checked".into(), "position ⌀0.05 to A B C on the ⌀8 hole (face 9): cut in the top setup with its datums".into()),
        ("checked".into(), "position ⌀0.6 to A B C on the 6 ⌀6.6 holes (faces 6, 7, 8, 10, 11 and 13): cut in the top setup with its datums".into()),
    ]);
    // The planned decision is superseded by the check, and both are in the schema.
    let planned: Vec<&Value> = plan["decisions"].as_array().unwrap().iter().filter(|d| d["rule"].as_str().is_some_and(|r| r.starts_with(RULE)) && d["outcome"] == "planned").collect();
    assert_eq!(planned.len(), 2);
    assert!(planned.iter().all(|d| d["superseded_by"].is_string() && d["tolerance"]["datums"].as_array().unwrap().len() == 3));
    assert!(plan["warnings"].as_array().unwrap().iter().all(|w| !w.as_str().unwrap().contains("re-zero")));
    valid(&plan);
}

#[test]
fn a_datum_no_pass_cuts_is_said() {
    // In one setup the bottom face is never cut.
    let plan = ordinary(&bottom_datum(), &example_tools());
    assert_eq!(checked(&plan)[0], ("checked".into(), "position ⌀0.05 to A B C on the ⌀8 hole (face 9): cut in the top setup with its datums; datum A (face 4) is not cut, so it is not checked".into()));
}

fn stepped(flip: bool, library: Value) -> Value {
    let (a, m) = (fixture("synthetic/stepped-plate.analysis.json"), fixture("synthetic/stepped-plate.mesh.json"));
    let mut library = library;
    if !flip { return finished(&capp::plan::plan(&a, Some(&m), &Default::default()).unwrap(), &library) }
    library["overrides"]["workholding_option"] = json!("vise_flip_face");
    finished(&capp::flip::plan(&a, &m, &library).unwrap(), &library)
}

fn placeholder(repeatability: Option<f64>) -> Value {
    let mut library = fixture("placeholder-tools.json");
    if let Some(mm) = repeatability { library["machines"][0]["setup_repeatability_mm"] = json!(mm); }
    library
}

#[test]
fn a_split_with_no_stated_repeatability_is_warned_of() {
    // The stepped plate: datum A is its bottom face (4), B and C side faces (0 and 5). In one
    // setup the bottom is not cut, and the two ⌀2.5 side holes are drilled in the front setup.
    let plan = stepped(false, placeholder(None));
    let found = checked(&plan);
    assert_eq!(found[0].0, "checked");
    let warning = "position ⌀0.2 to A B C on the 2 ⌀2.5 holes (faces 48 and 49): datum B (face 0) and datum C (face 5) in the top setup, the holes in the front setup, so it relies on the re-zero between the two setups; the machine states no setup_repeatability_mm, so whether a re-zero holds the 0.1 mm off true position it allows is not checked; datum A (face 4) is not cut, so it is not checked";
    assert_eq!(found[2], ("warning".into(), warning.into()));
    assert!(plan["warnings"].as_array().unwrap().iter().any(|w| w == warning), "{:#?}", plan["warnings"]);
    let d = plan["decisions"].as_array().unwrap().iter().find(|d| d["says"] == warning).unwrap();
    assert_eq!(d["setups"], json!(["top", "front"]));
    assert_eq!(d["features"].as_array().unwrap().len(), 2);
    assert_eq!(d["requirements"].as_array().unwrap().len(), 1);
    valid(&plan);
    // Flipped, the bottom is faced in the bottom setup: every tolerance spans it.
    let plan = stepped(true, placeholder(None));
    let found = checked(&plan);
    assert_eq!(found[0], ("warning".into(), "position ⌀2 to A B C on the ⌀10 hole (face 36): the hole, datum B (face 0) and datum C (face 5) in the top setup, datum A (face 4) in the bottom setup, so it relies on the re-zero between the two setups; the machine states no setup_repeatability_mm, so whether a re-zero holds the 1 mm off true position it allows is not checked".into()));
    assert!(found[2].1.contains("datum A (face 4) in the bottom setup, the holes in the front setup, so it relies on the re-zero between the three setups"), "{}", found[2].1);
    valid(&plan);
}

#[test]
fn a_split_is_checked_against_the_stated_repeatability() {
    // 0.15 mm: within the ⌀2's 1 mm and the ⌀0.4's 0.2 mm, more than the ⌀0.2's 0.1 mm.
    let found = checked(&stepped(true, placeholder(Some(0.15))));
    let outcomes: Vec<&str> = found.iter().map(|(o, _)| o.as_str()).collect();
    assert_eq!(outcomes, ["checked", "checked", "warning"]);
    assert!(found[0].1.ends_with("so it relies on the re-zero between the two setups; a re-zero holds 0.15 mm, within the 1 mm off true position it allows"), "{}", found[0].1);
    assert!(found[2].1.ends_with("a re-zero holds 0.15 mm, more than the 0.1 mm off true position it allows: cut them in one setup, or check the position after"), "{}", found[2].1);
    // Exactly at the allowance holds.
    let found = checked(&stepped(true, placeholder(Some(0.1))));
    assert!(found.iter().all(|(o, _)| o == "checked"), "{found:#?}");
}

#[test]
fn the_shop_s_repeatability_must_be_positive() {
    let mut plan = capp::plan::plan(&fixture("plate.analysis.json"), None, &Default::default()).unwrap();
    let err = capp::finish(&mut plan, &placeholder(Some(0.)), &[]).unwrap_err();
    assert!(err.contains("setup_repeatability_mm must be positive"), "{err}");
}
