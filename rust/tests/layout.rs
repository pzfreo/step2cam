//! Several copies of a part from one blank (setup.layout, #194): planned once on a blank that
//! holds them all, cut in one clamping copy by copy within each operation.
mod common;
use common::*;
use serde_json::{Value, json};

fn layout(choice: Value) -> Value {
    let mut library = example_tools();
    library["decisions"] = json!([{"rule": "setup.layout", "subject": "part", "choice": choice, "source": "user", "reason": "a batch"}]);
    library
}

fn decisions<'a>(plan: &'a Value, rule: &str) -> Vec<&'a Value> {
    plan["decisions"].as_array().unwrap().iter().filter(|d| d["rule"].as_str().is_some_and(|r| r.starts_with(rule))).collect()
}

fn valid(plan: &Value) {
    let schema: Value = serde_json::from_str(&std::fs::read_to_string(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../schemas/plan-1.schema.json")).unwrap()).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    assert!(validator.is_valid(plan), "{:?}", validator.iter_errors(plan).map(|e| e.to_string()).collect::<Vec<_>>());
}

#[test]
fn two_copies_of_the_plate_are_cut_in_one_clamping() {
    let (a, m) = (fixture("plate.analysis.json"), fixture("plate.mesh.json"));
    let out = step2cam::process(&a, &m, &layout(json!({"copies": [1, 2], "gap_mm": 10}))).unwrap();
    assert!(out["error"].is_null(), "{}", out["error"]);
    let plan = &out["plan"];
    // One setup, its stock holding both 100 mm plates 10 mm apart with 2 mm margins.
    let setups = plan["setups"].as_array().unwrap();
    assert_eq!(setups.len(), 1);
    assert_eq!(setups[0]["copies"], json!([[0., 0., 0.], [110., 0., 0.]]));
    assert_eq!(setups[0]["stock"]["max"][0], 214.);
    let chosen = decisions(plan, "setup.layout@");
    assert_eq!(chosen.len(), 1);
    assert_eq!(chosen[0]["outcome"], "chosen");
    let says = chosen[0]["says"].as_str().unwrap();
    assert!(says.starts_with("2 copies, 1 row × 2 columns with 10 mm between them (every 110 mm along X), cut in one clamping from one 214 × 80 × 12 mm blank, about 103 cm³ of stock a copy"), "{says}");
    assert!(says.ends_with("Planned singly, each would be cut in 1 clamping from its own 104 × 80 × 12 mm block, about 100 cm³: 2 clampings for the 2"), "{says}");
    // The supplied layout is accepted by it; this library has no dimensioned vise, so
    // flip-and-face is not offered.
    let supplied = &plan["supplied_decisions"][0];
    assert_eq!((&supplied["accepted"], &supplied["decision"]), (&json!(true), &chosen[0]["id"]), "{supplied}");
    let flip = decisions(plan, "setup.flip_face@");
    assert!(flip.iter().any(|d| d["chosen"]["unavailable_reason"].as_str().is_some_and(|r| r.contains("a mill with a dimensioned vise is required"))), "{flip:#?}");
    // One program: each operation on both copies before the next; roughing and facing once.
    assert_eq!(out["programs"].as_array().unwrap().len(), 1);
    let ids: Vec<&str> = out["programs"][0]["job"]["operations"].as_array().unwrap().iter().map(|o| o["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["top-1-facing", "top-2-roughing", "top-3-spot_drill-1", "top-3-spot_drill-2", "top-3-spot_drill-1.copy2", "top-3-spot_drill-2.copy2",
        "top-4-holes", "top-4-holes.copy2", "top-5-holes", "top-5-holes.copy2", "top-6-holes", "top-6-holes.copy2", "top-7-wall_finish", "top-7-wall_finish.copy2"]);
    // The copy's holes are the first's, 110 mm along X.
    let ops = out["programs"][0]["job"]["operations"].as_array().unwrap();
    let centers = |id: &str| ops.iter().find(|o| o["id"] == id).unwrap()["centers_mm"].clone();
    let (first, second) = (centers("top-4-holes"), centers("top-4-holes.copy2"));
    for (p, q) in first.as_array().unwrap().iter().zip(second.as_array().unwrap()) {
        assert!((q[0].as_f64().unwrap() - p[0].as_f64().unwrap() - 110.).abs() < 1e-9 && q[1] == p[1], "{p} {q}");
    }
    // The simulation compares both copies with the part: no gouge.
    assert_eq!(out["programs"][0]["material"]["gouge"]["definite_cells"], 0);
    let log = out["log"].to_string();
    assert!(log.contains("top-2-roughing: the 2 copies stay joined by the stock below Z-10.5: support them and cut each free (for example, saw them apart), then finish the band by hand or in a later setup"), "{log}");
    valid(plan);
}

#[test]
fn a_part_that_needs_another_setup_is_planned_singly() {
    // The stepped plate's ⌀2.5 side holes are drilled in a front setup, given a drill for them.
    let mut library = layout(json!({"copies": [1, 3], "gap_mm": 6}));
    with_drill_2_5(&mut library);
    let mut plan = capp::flip::plan(&fixture("synthetic/stepped-plate.analysis.json"), &fixture("synthetic/stepped-plate.mesh.json"), &library).unwrap();
    capp::finish(&mut plan, &library, &[]).unwrap();
    let warning = "the layout of 3 copies, 1 row × 3 columns with 6 mm between them is not used: the part also needs the front setup, and copies are planned only for a part cut in one setup; it is planned singly";
    assert!(plan["warnings"].as_array().unwrap().iter().any(|w| w == warning), "{:#?}", plan["warnings"]);
    assert!(plan["setups"].as_array().unwrap().iter().all(|s| s.get("copies").is_none()));
    let supplied = &plan["supplied_decisions"][0];
    assert_eq!((&supplied["accepted"], &supplied["refusal_reason"]), (&json!(false), &json!(warning)), "{supplied}");
}

fn with_drill_2_5(library: &mut Value) {
    let tools = library["tools"].as_array_mut().unwrap();
    let mut drill = tools.iter().find(|t| t["type"] == "drill").unwrap().clone();
    drill["id"] = json!("dr2.5");
    drill["diameter"] = json!(2.5);
    tools.push(drill);
}

#[test]
fn a_part_cut_in_one_setup_once_finished_is_laid_out() {
    // With no ⌀2.5 drill, the stepped plate's side holes are left out and its front setup cuts
    // nothing: the finished part is cut in one clamping, so the copies are laid out.
    let library = layout(json!({"copies": [1, 3], "gap_mm": 6}));
    let mut plan = capp::flip::plan(&fixture("synthetic/stepped-plate.analysis.json"), &fixture("synthetic/stepped-plate.mesh.json"), &library).unwrap();
    capp::finish(&mut plan, &library, &[]).unwrap();
    assert_eq!(plan["setups"][0]["copies"].as_array().map(Vec::len), Some(3));
    assert_eq!(plan["supplied_decisions"][0]["accepted"], true);
}

#[test]
fn a_layout_that_is_not_one_is_refused() {
    for choice in [json!({"copies": [1, 1], "gap_mm": 5}), json!({"copies": [2], "gap_mm": 5}), json!({"copies": [1, 2], "gap_mm": -1}), json!({"copies": [1, 2]})] {
        let library = layout(choice.clone());
        let mut plan = capp::flip::plan(&fixture("plate.analysis.json"), &fixture("plate.mesh.json"), &library).unwrap();
        capp::finish(&mut plan, &library, &[]).unwrap();
        assert!(plan["supplied_decisions"][0]["refusal_reason"].as_str().is_some_and(|r| r.starts_with("the choice must be {\"copies\": [rows, columns]")), "{choice}: {}", plan["supplied_decisions"]);
        assert!(plan["setups"].as_array().unwrap().iter().all(|s| s.get("copies").is_none()));
    }
}

#[test]
fn copies_in_rows_and_columns_go_along_x_and_y() {
    let library = layout(json!({"copies": [2, 2], "gap_mm": 6}));
    let plan = capp::flip::plan(&fixture("plate.analysis.json"), &fixture("plate.mesh.json"), &library).unwrap();
    // The plate is 100 × 60: columns every 106 mm along X, rows every 66 mm along Y.
    assert_eq!(plan["setups"][0]["copies"], json!([[0., 0., 0.], [106., 0., 0.], [0., 66., 0.], [106., 66., 0.]]));
    let says = decisions(&plan, "setup.layout@")[0]["says"].as_str().unwrap();
    assert!(says.starts_with("4 copies, 2 rows × 2 columns with 6 mm between them (every 106 mm along X and 66 mm along Y)"), "{says}");
}

fn layout_warning(plan: &Value) -> String {
    plan["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).find(|w| w.starts_with("the layout of")).unwrap_or_default().to_string()
}

#[test]
fn a_gap_the_wall_finish_reaches_across_is_refused() {
    // The plate's outside wall is finished by a tool that runs past the part, a radius out and a
    // tangent lead on: a 3 mm gap would cut into the next copy, so the layout is not used.
    let (a, m) = (fixture("plate.analysis.json"), fixture("plate.mesh.json"));
    let out = step2cam::process(&a, &m, &layout(json!({"copies": [1, 2], "gap_mm": 3}))).unwrap();
    assert!(out["error"].is_null(), "{}", out["error"]);
    let plan = &out["plan"];
    let warning = layout_warning(plan);
    assert!(warning.starts_with("the layout of 2 copies, 1 row × 2 columns with 3 mm between them is not used: top-") && warning.contains("wall_finish") && warning.contains("beyond the 3 mm gap into the next copy: a gap of at least"), "{warning}");
    assert!(plan["setups"].as_array().unwrap().iter().all(|s| s.get("copies").is_none()));
    assert_eq!(plan["supplied_decisions"][0]["accepted"], false);
    assert!(!out["programs"].as_array().unwrap().is_empty());
    valid(plan);
}

#[test]
fn a_blank_too_big_for_the_machine_is_refused() {
    // 4 × 5 plates make a blank over 500 mm long: the part is planned singly, not dropped.
    let (a, m) = (fixture("plate.analysis.json"), fixture("plate.mesh.json"));
    let out = step2cam::process(&a, &m, &layout(json!({"copies": [4, 5], "gap_mm": 10}))).unwrap();
    assert!(out["error"].is_null(), "{}", out["error"]);
    let warning = layout_warning(&out["plan"]);
    assert!(warning.starts_with("the layout of 20 copies, 4 rows × 5 columns with 10 mm between them is not used: its ") && warning.contains("mm blank"), "{warning}");
    assert_eq!(out["plan"]["supplied_decisions"][0]["accepted"], false);
    assert!(!out["programs"].as_array().unwrap().is_empty());
}

#[test]
fn copies_flipped_are_sawn_apart_and_each_faced_in_turn() {
    // The plate two up on the Haas, 20 mm apart (its em20 wall finish reaches a diameter out).
    let (a, m) = (fixture("plate.analysis.json"), fixture("plate.mesh.json"));
    let mut library = fixture("../../libraries/haas-vf2.json");
    library["decisions"] = json!([{"rule": "setup.layout", "subject": "part", "choice": {"copies": [1, 2], "gap_mm": 20}, "source": "user", "reason": "a batch"}]);
    let out = step2cam::process(&a, &m, &library).unwrap();
    assert!(out["error"].is_null(), "{}", out["error"]);
    let plan = &out["plan"];
    // Flip-and-face finishes the copies, so it is chosen over the ordinary layout.
    assert_eq!(plan["workholding"]["chosen"], "vise_flip_face");
    let setups = plan["setups"].as_array().unwrap();
    assert_eq!(setups.iter().map(|s| s["id"].as_str().unwrap()).collect::<Vec<_>>(), ["top", "bottom"]);
    // The blank holds both copies with the sacrificial stock below them.
    assert_eq!(setups[0]["copies"], json!([[0., 0., 0.], [120., 0., 0.]]));
    assert_eq!(setups[0]["stock"]["max"][0], 224.);
    assert!(setups[1].get("copies").is_none());
    let says = decisions(plan, "setup.layout@")[0]["says"].as_str().unwrap();
    assert!(says.contains("until they are sawn apart between them; each is then finished in a setup of its own, in turn: 3 clampings for the 2. Planned singly, each would be cut in 2 clampings"), "{says}");
    // Before the bottom setup: saw them free, leaving no more than the 2 mm margin the facing covers.
    let step = &setups[1]["before_setup"];
    assert_eq!((&step["kind"], &step["copies"], &step["after_setup"]), (&json!("saw_apart"), &json!(2), &json!("top")), "{step}");
    assert!(step["says"].as_str().unwrap().contains("saw each copy free on every side, leaving no more than 2 mm of stock round it"), "{step}");
    assert_eq!(setups[1]["flip_seating"]["residual_margin_mm"], 2.);
    // The bottom setup starts from the first copy's stock alone, with the 2 mm round it that the
    // saw leaves and its facing covers (the 100 × 60 mm part sits at the origin of that frame).
    let stock = &setups[1]["stock"];
    assert!(stock["min"][0].as_f64().unwrap() <= -2. && stock["max"][0].as_f64().unwrap() >= 102., "{stock}");
    assert!(stock["min"][1].as_f64().unwrap() <= -2. && stock["max"][1].as_f64().unwrap() >= 62., "{stock}");
    assert!(stock["max"][0].as_f64().unwrap() < 110., "only the first copy: {stock}");
    assert!(setups[1]["stock_note"].as_str().unwrap().contains("stock outside its footprint is dropped"), "{}", setups[1]["stock_note"]);
    for program in out["programs"].as_array().unwrap() {
        assert_eq!(program["material"]["gouge"]["definite_cells"], 0, "{}", program["setup"]);
    }
    assert!(out["log"].to_string().contains("top-2-roughing: the 2 copies stay joined by the sacrificial stock below the part bottom: saw them apart, then finish each in turn in the next setup"), "{}", out["log"]);
    valid(plan);
}

#[test]
fn a_gap_too_close_for_the_wall_finish_is_planned_singly_with_flip_offered_too() {
    // The placeholder library's em6 wall finish needs a gap of 6 mm: at 4 mm the layout is
    // judged too close for the flipped plan as for the ordinary one, and planned singly.
    let (a, m) = (fixture("plate.analysis.json"), fixture("plate.mesh.json"));
    let mut library = fixture("placeholder-tools.json");
    library["decisions"] = json!([{"rule": "setup.layout", "subject": "part", "choice": {"copies": [1, 2], "gap_mm": 4}, "source": "user", "reason": "a batch"}]);
    let out = step2cam::process(&a, &m, &library).unwrap();
    let plan = &out["plan"];
    assert!(plan["setups"].as_array().unwrap().iter().all(|s| s.get("copies").is_none()));
    assert!(plan["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("a gap of at least 6 mm is needed")), "{:#?}", plan["warnings"]);
}

#[test]
fn a_stated_stock_too_thin_for_the_flipped_blank_withholds_the_flip() {
    // 12 mm holds the plates two up but not flip-and-face's sacrificial bottom stock: the
    // ordinary layout uses the stated stock, and flip-and-face is not offered.
    let (a, m) = (fixture("plate.analysis.json"), fixture("plate.mesh.json"));
    let mut library = fixture("../../libraries/haas-vf2.json");
    library["decisions"] = json!([
        {"rule": "setup.layout", "subject": "part", "choice": {"copies": [1, 2], "gap_mm": 20}, "source": "user", "reason": "a batch"},
        {"rule": "setup.standard_sizes", "subject": "part", "choice": {"size_mm": [230, 70, 12]}, "source": "user", "reason": "the bar on the bench"}]);
    let out = step2cam::process(&a, &m, &library).unwrap();
    let plan = &out["plan"];
    assert_eq!(plan["setups"][0]["stock_size"]["kind"], "stated");
    assert!(plan["setups"][0]["copies"].is_array());
    let flip = decisions(plan, "setup.flip_face@");
    assert!(flip.iter().any(|d| d["says"].as_str().unwrap().contains("the stated stock, 230 × 70 × 12 mm, cannot be used for it")), "{flip:#?}");
}
