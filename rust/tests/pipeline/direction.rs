//! #190: the main machining direction follows the part's holes, not the file's axes.
use crate::common;
use serde_json::Value;
use std::{fs, path::PathBuf};

fn fixture(path: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(path);
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}
fn part(name: &str) -> (Value, Value) {
    (
        fixture(&format!("tests/fixtures/synthetic/orientation/{name}.analysis.json")),
        fixture(&format!("tests/fixtures/synthetic/orientation/{name}.mesh.json")),
    )
}
fn tools(with_machines: bool) -> Value {
    let mut tools = fixture("tests/fixtures/placeholder-tools.json");
    if !with_machines {
        tools.as_object_mut().unwrap().remove("machines");
    }
    tools
}
fn run(name: &str, with_machines: bool) -> Value {
    let (analysis, mesh) = part(name);
    let out = common::process_cached(&analysis, &mesh, &tools(with_machines)).unwrap();
    assert!(out["error"].is_null(), "{name}: {}", out["error"]);
    out
}
/// Each setup's operation kinds, sorted, then the setups by their number of operations: what the
/// plan cuts, whatever the setups are called.
fn shape(out: &Value) -> Vec<Vec<String>> {
    let mut setups: Vec<Vec<String>> = out["plan"]["setups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let mut kinds: Vec<String> = s["operations"].as_array().unwrap().iter().map(|o| o["kind"].as_str().unwrap().to_string()).collect();
            kinds.sort();
            kinds
        })
        .collect();
    setups.sort();
    setups
}
fn direction_decisions(out: &Value) -> Vec<Value> {
    out["plan"]["decisions"].as_array().unwrap().iter().filter(|d| d["rule"].as_str().unwrap().starts_with("setup.direction@")).cloned().collect()
}

/// The plate lying flat and the same plate on its edge are one job.
#[test]
fn a_plate_on_its_edge_plans_like_the_plate_lying_flat() {
    let flat = run("plate-flat", false);
    let edge = run("plate-on-edge", false);
    assert_eq!(shape(&edge), shape(&flat));
    assert_eq!(edge["plan"]["setups"].as_array().unwrap().len(), 1, "{}", edge["plan"]["setups"]);
}

/// The top is what plans have always used, so choosing it is no decision to state; choosing another
/// direction is, with the count that decided it.
#[test]
fn only_a_direction_other_than_the_top_is_stated() {
    assert!(direction_decisions(&run("plate-flat", false)).is_empty());
    let edge = direction_decisions(&run("plate-on-edge", false));
    assert_eq!(edge.len(), 1, "{edge:?}");
    assert_eq!(edge[0]["outcome"], "chosen");
    assert_ne!(edge[0]["chosen"]["direction"], "top");
    assert!(edge[0]["says"].as_str().unwrap().contains("the most holes can be cut from it"), "{}", edge[0]["says"]);
}

/// Flip-and-face is planned from the top only. On a part whose main direction is another it is
/// unavailable, and says why; the ordinary plan stands.
#[test]
fn flip_and_face_is_unavailable_when_the_main_direction_is_not_the_top() {
    let out = run("plate-on-edge", true);
    let flip = out["plan"]["workholding"]["candidates"].as_array().unwrap().iter().find(|c| c["id"] == "vise_flip_face").unwrap_or_else(|| panic!("{}", out["plan"]["workholding"]));
    assert_eq!(flip["available"], false, "{flip}");
    assert!(flip["reason"].as_str().unwrap().contains("top direction only"), "{flip}");
    assert!(out["plan"]["setups"].as_array().unwrap().iter().all(|s| s["id"] != "bottom"));
}
