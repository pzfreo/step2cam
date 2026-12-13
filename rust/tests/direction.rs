//! The sides the user states (setup.direction) and the grip for the main setup (#182).
mod common;
use common::*;
use serde_json::{Value, json};

fn with(decisions: Value) -> Value {
    let mut library = example_tools();
    library["decisions"] = decisions;
    library
}

fn planned(part: &str, library: &Value) -> Value {
    let mut plan = capp::flip::plan(&fixture(&format!("{part}.analysis.json")), &fixture(&format!("{part}.mesh.json")), library).unwrap();
    capp::finish(&mut plan, library, &[]).unwrap();
    plan
}

fn chosen<'a>(plan: &'a Value, rule: &str) -> Vec<&'a Value> {
    plan["decisions"].as_array().unwrap().iter().filter(|d| d["rule"].as_str().is_some_and(|r| r.starts_with(rule)) && d["outcome"] == "chosen").collect()
}

fn with_drill_2_5(library: &mut Value) {
    let tools = library["tools"].as_array_mut().unwrap();
    let mut drill = tools.iter().find(|t| t["type"] == "drill").unwrap().clone();
    drill["id"] = json!("dr2.5");
    drill["diameter"] = json!(2.5);
    tools.push(drill);
}

#[test]
fn the_stated_main_side_is_roughed_from() {
    let library = with(json!([{"rule": "setup.direction", "subject": "part", "choice": {"main": "bottom"}, "source": "user", "reason": "the drawing's datum face is the bottom"}]));
    let plan = planned("plate", &library);
    assert_eq!(plan["setups"][0]["id"], "bottom", "{:#?}", plan["setups"]);
    let d = chosen(&plan, "setup.direction@");
    assert_eq!(d.len(), 1, "{d:#?}");
    let says = d[0]["says"].as_str().unwrap();
    assert!(says.starts_with("main machining direction bottom, as stated"), "{says}");
    let supplied = &plan["supplied_decisions"][0];
    assert_eq!((&supplied["accepted"], &supplied["decision"]), (&json!(true), &d[0]["id"]), "{supplied}");
}

#[test]
fn a_side_not_machined_gets_no_setup_and_its_holes_say_why() {
    // The stepped plate's ⌀2.5 side holes are drilled from the front, given a drill.
    let mut library = with(json!([{"rule": "setup.direction", "subject": "part", "choice": {"not_machined": ["front", "back"]}, "source": "user", "reason": "the sides are finished elsewhere"}]));
    with_drill_2_5(&mut library);
    let plan = planned("synthetic/stepped-plate", &library);
    let setups: Vec<&str> = plan["setups"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap()).collect();
    assert!(!setups.contains(&"front") && !setups.contains(&"back"), "{setups:?}");
    let skipped: Vec<&Value> = plan["skipped"].as_array().unwrap().iter().filter(|s| s["reason"].as_str().is_some_and(|r| r.contains("stated as not machined"))).collect();
    assert!(!skipped.is_empty(), "{:#?}", plan["skipped"]);
    assert_eq!(skipped[0]["reason"], "entered only from the front side, which is stated as not machined");
    let says = chosen(&plan, "setup.direction@")[0]["says"].as_str().unwrap();
    assert!(says.ends_with("; not machined, as stated: front, back"), "{says}");
    assert_eq!(plan["supplied_decisions"][0]["accepted"], true);
}

#[test]
fn a_direction_that_is_not_one_is_refused() {
    for choice in [json!({"main": "up"}), json!({}), json!({"main": "top", "not_machined": ["top"]}), json!({"not_machined": ["top", "bottom", "front", "back", "left", "right"]}), json!({"main": "top", "also": 1})] {
        let library = with(json!([{"rule": "setup.direction", "subject": "part", "choice": choice, "source": "user", "reason": "test"}]));
        let plan = planned("plate", &library);
        let supplied = &plan["supplied_decisions"][0];
        assert!(supplied["refusal_reason"].as_str().is_some_and(|r| r.starts_with("the choice must be {\"main\"")), "{choice}: {supplied}");
        assert_eq!(plan["setups"][0]["id"], "top");
    }
}

#[test]
fn a_grip_stated_for_the_main_setup_is_used() {
    let mut library = with(json!([{"rule": "machine.clamping", "subject": "main", "choice": {"axis": "x", "grip_height_mm": 5}, "source": "user", "reason": "the grip entered on the page"}]));
    library["machines"][0]["workholding"] = json!([{"kind": "vise", "max_jaw_opening_mm": 150, "jaw_width_mm": 150, "jaw_height_mm": 40}]);
    let plan = planned("plate", &library);
    let clamping = &plan["setups"][0]["clamping"];
    let supplied = &plan["supplied_decisions"][0];
    assert_eq!(supplied["accepted"], true, "{supplied}");
    assert_eq!((&clamping["faces"], &clamping["grip_height_mm"]), (&json!(["stock.x.min", "stock.x.max"]), &json!(5.0)), "{clamping:#}");
}

#[test]
fn the_flip_plan_keeps_the_stated_main_side() {
    let mut library = with(json!([{"rule": "setup.direction", "subject": "part", "choice": {"main": "bottom"}, "source": "user", "reason": "test"}]));
    library["machines"][0]["workholding"] = json!([{"kind": "vise", "max_jaw_opening_mm": 150, "jaw_width_mm": 100, "jaw_height_mm": 20}]);
    library["overrides"] = json!({"workholding_option": "vise_flip_face"});
    let plan = planned("plate", &library);
    let flip = plan["decisions"].as_array().unwrap().iter().find(|d| d["rule"].as_str().is_some_and(|r| r.starts_with("setup.flip_face@")) && d["outcome"] == "chosen");
    assert!(flip.is_some(), "the flip is planned: {:#?}", plan["warnings"]);
    assert_eq!(plan["setups"][0]["id"], "bottom");
    assert_eq!(chosen(&plan, "setup.direction@").len(), 1);
    assert_eq!(plan["supplied_decisions"][0]["accepted"], true, "{}", plan["supplied_decisions"]);
}
