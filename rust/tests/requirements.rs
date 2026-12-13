//! Drawing requirements the plan does not act on are warned of, one each, with where they apply.
mod common;
use common::fixture;
use serde_json::{Value, json};

/// The plan's requirement.not_acted_on decisions.
fn unacted(analysis: &str) -> (Value, Vec<Value>) {
    let plan = capp::plan::plan(&fixture(analysis), None, &Default::default()).unwrap();
    let found = plan["decisions"].as_array().unwrap().iter().filter(|d| d["rule"] == "requirement.not_acted_on@1").cloned().collect();
    (plan, found)
}

fn by_key<'a>(found: &'a [Value], key: &str) -> &'a Value {
    let mut hits = found.iter().filter(|d| d["requirements"].as_array().unwrap().iter().any(|k| k == key));
    let hit = hits.next().unwrap_or_else(|| panic!("no warning for {key}"));
    assert!(hits.next().is_none(), "{key} warned of twice");
    hit
}

#[test]
fn stepped_plate_names_each_requirement_not_acted_on() {
    let (plan, found) = unacted("synthetic/stepped-plate.analysis.json");
    for d in &found {
        assert_eq!(d["outcome"], "warning");
        assert!(plan["warnings"].as_array().unwrap().contains(&d["says"]), "{d}");
    }
    let says = |key: &str| by_key(&found, key)["says"].as_str().unwrap().to_string();
    assert_eq!(says("part.general_tolerance"), "general tolerance ISO 2768-m: not checked");
    assert_eq!(says("part.surface_finish"), "surface finish Ra 3.2: not checked");
    assert!(says("part.edges").contains("Break sharp edges 0.2 max"));
    assert_eq!(says("datum.A.flatness"), "flatness 0.02 on datum A (face 4): not checked");
    assert_eq!(says("datum.B.control"), "perpendicularity 0.05 on datum B (face 0): not checked");
    assert_eq!(says("datum.C.control"), "perpendicularity 0.05 on datum C (face 5): not checked");
    // The ⌀10 H7 hole goes through and has no thread: it is reamed, so not warned of here. With
    // no ⌀10 H7 reamer in the library, resolving the tools warns of it instead.
    assert!(!found.iter().any(|d| d["requirements"].as_array().unwrap().iter().any(|k| k == "hole.function:holes:36")));
    let resolved = common::finished(&plan, &common::example_tools());
    let fit: Vec<&Value> = resolved["decisions"].as_array().unwrap().iter().filter(|d| d["rule"] == "requirement.not_acted_on@1" && d["says"].as_str().unwrap().starts_with("fit H7")).collect();
    assert_eq!(fit.len(), 1, "{fit:?}");
    assert_eq!(fit[0]["features"], json!(["holes:36"]));
    assert_eq!(fit[0]["says"], "fit H7 on the ⌀10 hole: not held: no H7 reamer of that size in the library, so they are cut to the drawn size");
    // One warning for the position tolerances; the general pattern has none (Specify asks none).
    let position = by_key(&found, "hole.position:holes:36");
    let mut keys: Vec<&str> = position["requirements"].as_array().unwrap().iter().map(|k| k.as_str().unwrap()).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["hole.position:hole_patterns.rectangle:16.29.35.45", "hole.position:hole_patterns.set:48.49.57.58", "hole.position:holes:36"]);
    assert_eq!(position["says"], "position not checked: ⌀0.4 on the 4 ⌀4.4 holes (clearance H11); ⌀0.2 on the 2 ⌀2.5 holes (tapped M3); ⌀2 on the ⌀10 hole (fit H7)");
    // Acted on: the M3 thread and its full-thread depth, the M4 clearance size, the material;
    // datums and locating are choices; Specify asks no position of the general pattern and
    // writes none.
    let keys: Vec<&str> = found.iter().flat_map(|d| d["requirements"].as_array().unwrap().iter().map(|k| k.as_str().unwrap())).collect();
    for key in ["hole.function:hole_patterns.set:48.49.57.58", "hole.full_thread:hole_patterns.set:48.49.57.58",
        "hole.function:hole_patterns.rectangle:16.29.35.45", "hole.position:hole_patterns.rectangle:17.22.30.31",
        "part.material", "part.coating", "part.heat_treatment", "part.locating", "datum.A"] {
        assert!(!keys.contains(&key), "{key}: {keys:?}");
    }
    // The H7 fit is acted on: the hole goes through, so it is reamed.
    assert_eq!(found.len(), 7, "{found:#?}");
}

#[test]
fn answers_to_questions_not_asked_under_the_locating_mode_are_not_warned_of() {
    // Under "± dimensions" Specify asks no datum flatness or control, position or runout; under
    // "position tolerances" no ± location. Callers keep both modes' answers.
    let mut analysis = fixture("synthetic/stepped-plate.analysis.json");
    analysis["resume"]["answers"]["hole.location:holes:36"] = json!("±0.1");
    let warned = |analysis: &Value| -> Vec<String> {
        let plan = capp::plan::plan(analysis, None, &Default::default()).unwrap();
        plan["decisions"].as_array().unwrap().iter().filter(|d| d["rule"] == "requirement.not_acted_on@1")
            .flat_map(|d| d["requirements"].as_array().unwrap().iter().map(|k| k.as_str().unwrap().to_string())).collect()
    };
    let positional = warned(&analysis);
    assert!(positional.iter().any(|k| k == "datum.A.flatness") && positional.iter().any(|k| k.starts_with("hole.position:")), "{positional:?}");
    assert!(!positional.iter().any(|k| k.starts_with("hole.location:")), "{positional:?}");
    analysis["resume"]["answers"]["part.locating"] = json!("± dimensions");
    let plus_minus = warned(&analysis);
    assert!(plus_minus.iter().any(|k| k == "hole.location:holes:36"), "{plus_minus:?}");
    for k in &plus_minus {
        assert!(!k.starts_with("hole.position:") && !k.ends_with(".flatness") && !k.ends_with(".control"), "{k}: {plus_minus:?}");
    }
}

#[test]
fn turned_fits_and_runouts_are_named() {
    let (_, found) = unacted("spindle.analysis.json");
    let fit = by_key(&found, "diameter.fit:turned_steps:6");
    assert_eq!(fit["features"], json!(["turned_steps:6"]));
    assert!(fit["says"].as_str().unwrap().starts_with("fit h6 on the ⌀"), "{fit}");
    let runout = by_key(&found, "diameter.runout:turned_steps:2");
    assert_eq!(by_key(&found, "diameter.runout:turned_steps:9")["id"], runout["id"]);
    assert!(runout["says"].as_str().unwrap().starts_with("runout not checked: 0.02 on"), "{runout}");
}

#[test]
fn a_part_with_no_requirements_has_no_such_warning() {
    let (_, found) = unacted("synthetic/square-slots.analysis.json");
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_fit_on_a_pattern_names_its_holes() {
    let mut analysis = fixture("plate.analysis.json");
    analysis["table"] = json!({"rows": []}); // only the answer below, not what the file's PMI states
    analysis["resume"] = json!({"answers": {"hole.function:hole_patterns.grid:6.7.8.10.11.13": "fit:H7"}});
    let planned = capp::plan::plan(&analysis, None, &Default::default()).unwrap();
    // Through holes: reamed, so warned of only when no reamer of the fit is in the library.
    assert!(!planned["decisions"].as_array().unwrap().iter().any(|d| d["rule"] == "requirement.not_acted_on@1"), "{}", planned["decisions"]);
    let plan = common::finished(&planned, &common::example_tools());
    let fits: Vec<&Value> = plan["decisions"].as_array().unwrap().iter().filter(|d| d["rule"] == "requirement.not_acted_on@1").collect();
    assert_eq!(fits.len(), 1, "{fits:?}");
    let mut holes: Vec<&str> = fits[0]["features"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).collect();
    holes.sort_unstable();
    assert_eq!(holes, ["holes:10", "holes:11", "holes:13", "holes:6", "holes:7", "holes:8"]);
    assert!(fits[0]["says"].as_str().unwrap().starts_with("fit H7 on the 6 ⌀"), "{}", fits[0]["says"]);
}

/// The plate with two face finishes as specify-pmi reads them back from a file's PMI: Ra 1.6 on
/// the ⌀8 hole's bore (face 9), and Ra 0.8 on the top face (2) and the −X side (0).
fn face_finishes() -> Value {
    let mut analysis = fixture("plate.analysis.json");
    let existing = analysis["existing"].as_array_mut().unwrap();
    existing.push(json!({"kind": "note", "type": "surface finish", "faces": [9], "number": 101, "text": "√ Ra 1.6", "finish": "Ra 1.6"}));
    existing.push(json!({"kind": "note", "type": "surface finish", "faces": [2, 0], "number": 102, "text": "√ Ra 0.8", "finish": "Ra 0.8"}));
    analysis
}

fn finish_warnings(plan: &Value) -> Vec<String> {
    plan["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).filter(|w| w.starts_with("surface finish Ra 1.6") || w.starts_with("surface finish Ra 0.8")).map(String::from).collect()
}

#[test]
fn face_finishes_in_the_pmi_name_their_holes_and_faces() {
    let plan = capp::plan::plan(&face_finishes(), None, &Default::default()).unwrap();
    assert_eq!(finish_warnings(&plan), [
        "surface finish Ra 1.6 on the ⌀8 hole (face 9): not checked",
        "surface finish Ra 0.8 on face 2 (+Z plane, 5731 mm²) and face 0 (−X plane, 600 mm²): not checked",
    ]);
    let hole = plan["decisions"].as_array().unwrap().iter().find(|d| d["says"].as_str().unwrap().starts_with("surface finish Ra 1.6")).unwrap();
    assert_eq!(hole["features"], json!(["holes:9"]));
    assert_eq!(hole["requirements"], json!(["pmi:#101"]));
}

#[test]
fn once_the_tools_are_known_a_face_finish_says_what_cuts_its_surfaces() {
    let plan = capp::plan::plan(&face_finishes(), None, &Default::default()).unwrap();
    let done = common::finished(&plan, &common::example_tools());
    let said = [
        // The example library has no ⌀8 drill: the hole is bored. The top is faced; nothing faces the side.
        "surface finish Ra 1.6 on the ⌀8 hole (face 9): not checked; the hole is bored with em6; the library states no finish (finish_ra_um) for em6",
        "surface finish Ra 0.8 on face 2 (+Z plane, 5731 mm²) and face 0 (−X plane, 600 mm²): not checked; face 2 is faced in the top setup with em6; no facing, flat or wall pass is planned on face 0; the library states no finish (finish_ra_um) for em6",
    ];
    assert_eq!(finish_warnings(&done), said);
    // Finishing again replaces the words, not adds to them.
    assert_eq!(finish_warnings(&common::finished(&done, &common::example_tools())), said);
    // The plate's ⌀8 hole is H7: with a ⌀7.8 drill and an 8 H7 reamer it is reamed.
    let mut tools = common::example_tools();
    let list = tools["tools"].as_array_mut().unwrap();
    let mut drill = list.iter().find(|t| t["id"] == "drill6.6").unwrap().clone();
    drill["id"] = json!("drill7.8");
    drill["diameter"] = json!(7.8);
    drill["number"] = json!(11);
    list.push(drill);
    list.push(common::example_reamer(8., "H7", 7.8));
    let reamed = common::finished(&plan, &tools);
    assert_eq!(finish_warnings(&reamed)[0], "surface finish Ra 1.6 on the ⌀8 hole (face 9): not checked; the hole is reamed with reamer8h7; the library states no finish (finish_ra_um) for reamer8h7");
}

#[test]
fn a_finish_a_question_row_answers_is_not_warned_of_twice() {
    let mut analysis = fixture("plate.analysis.json");
    let mut row = analysis["table"]["rows"].as_array().unwrap().iter().find(|r| r["id"] == "part.surface_finish").cloned().unwrap();
    analysis["existing"].as_array_mut().unwrap().push(json!({"kind": "note", "type": "surface finish", "faces": [2], "number": 103, "finish": "Ra 3.2"}));
    row["requirements"] = json!([{"number": "#103"}]);
    let rows = analysis["table"]["rows"].as_array_mut().unwrap();
    let at = rows.iter().position(|r| r["id"] == "part.surface_finish").unwrap();
    rows[at] = row;
    let plan = capp::plan::plan(&analysis, None, &Default::default()).unwrap();
    assert!(!plan["warnings"].to_string().contains("on face 2"), "{}", plan["warnings"]);
}

/// The stepped plate with face finishes that test the wording: holes finished differently, part
/// of a two-face hole, a rounded corner, the outside walls and an inclined face.
fn stepped_finishes() -> (Value, Value) {
    let mut analysis = fixture("synthetic/stepped-plate.analysis.json");
    let existing = analysis["existing"].as_array_mut().unwrap();
    for (number, faces) in [(201, json!([16, 36, 45, 17])), (202, json!([48])), (203, json!([2])), (204, json!([0, 33])), (205, json!([10]))] {
        existing.push(json!({"kind": "note", "type": "surface finish", "faces": faces, "number": number, "text": "√ Ra 6.3", "finish": "Ra 6.3"}));
    }
    (analysis, fixture("synthetic/stepped-plate.mesh.json"))
}

fn stepped_said(analysis: &Value, mesh: &Value) -> Vec<String> {
    let plan = capp::plan::plan(analysis, Some(mesh), &Default::default()).unwrap();
    let done = common::finished(&plan, &common::example_tools());
    done["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).filter(|w| w.starts_with("surface finish Ra 6.3")).map(String::from).collect()
}

#[test]
fn every_face_a_finish_is_on_is_accounted_for() {
    let (analysis, mesh) = stepped_finishes();
    assert_eq!(stepped_said(&analysis, &mesh), [
        // Holes finished by different tools are grouped by tool, and named by size.
        "surface finish Ra 6.3 on 4 holes (faces 16, 17, 36 and 45): not checked; the 2 ⌀4.4 holes and the ⌀3.3 hole are bored with em3; the ⌀10 hole is bored with em6; the library states no finish (finish_ra_um) for em3 and em6",
        // One face of a two-face side hole: the hole is left out with the example tools.
        "surface finish Ra 6.3 on face 48 (part of the ⌀2.5 hole): not held; face 48's hole is not cut",
        "surface finish Ra 6.3 on face 2: not checked; face 2 is not a hole or a plane, so what cuts it is not worked out",
        "surface finish Ra 6.3 on face 0 (−X plane, 600 mm²) and face 33 (+X plane, 600 mm²): not checked; face 0 is finished with the outside wall in the top setup with em6; face 33 is finished with the outside wall in the top setup with em6; the library states no finish (finish_ra_um) for em6",
        "surface finish Ra 6.3 on face 10 (inclined plane, 98 mm²): not checked; no facing, flat or wall pass is planned on face 10",
    ]);
}

#[test]
fn a_face_without_plane_data_is_read_from_its_direction_and_centroid() {
    // specify leaves `plane` out when it cannot measure the face; `direction` and `centroid` are always there.
    let (mut analysis, mesh) = stepped_finishes();
    for face in analysis["faces"].as_array_mut().unwrap() {
        face.as_object_mut().unwrap().remove("plane");
    }
    let said = stepped_said(&analysis, &mesh);
    assert!(said.contains(&"surface finish Ra 6.3 on face 0 (−X plane, 600 mm²) and face 33 (+X plane, 600 mm²): not checked; face 0 is finished with the outside wall in the top setup with em6; face 33 is finished with the outside wall in the top setup with em6; the library states no finish (finish_ra_um) for em6".to_string()), "{said:#?}");
}

#[test]
fn a_tapped_hole_s_finish_names_the_tap() {
    let mut analysis = common::tapped(json!({"hole.function:holes:12": "tapped:M5"}), fixture("plate.analysis.json"));
    analysis["existing"].as_array_mut().unwrap().push(json!({"kind": "note", "type": "surface finish", "faces": [12], "number": 103, "finish": "Ra 6.3"}));
    let plan = capp::plan::plan(&analysis, None, &Default::default()).unwrap();
    let mut tools = common::example_tools();
    tools["tools"].as_array_mut().unwrap().push(common::example_tap(5., 0.8, 3.));
    let done = common::finished(&plan, &tools);
    let said: Vec<&str> = done["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).filter(|w| w.starts_with("surface finish Ra 6.3")).collect();
    assert_eq!(said, ["surface finish Ra 6.3 on the ⌀4.2 hole (face 12): not checked; the hole is threaded with tap; the library states no finish (finish_ra_um) for tap"]);
}

#[test]
fn a_plan_with_face_finishes_matches_the_plan_schema() {
    let schema: Value = serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../schemas/plan-1.schema.json")).unwrap()).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let (analysis, mesh) = stepped_finishes();
    let plan = capp::plan::plan(&analysis, Some(&mesh), &Default::default()).unwrap();
    for doc in [&plan, &common::finished(&plan, &common::example_tools())] {
        let errors: Vec<String> = validator.iter_errors(doc).map(|e| format!("{e} at {}", e.instance_path())).take(5).collect();
        assert!(errors.is_empty(), "{}", errors.join("\n"));
    }
}

fn stating(mut tools: Value, finishes: &[(&str, f64)]) -> Value {
    for t in tools["tools"].as_array_mut().unwrap() {
        if let Some((_, ra)) = finishes.iter().find(|(id, _)| t["id"] == *id) { t["finish_ra_um"] = json!(ra); }
    }
    tools
}

#[test]
fn a_finish_the_tools_are_stated_to_leave_is_held() {
    let plan = capp::plan::plan(&face_finishes(), None, &Default::default()).unwrap();
    let done = common::finished(&plan, &stating(common::example_tools(), &[("em6", 0.8)]));
    // The bored hole is held, so it is no longer a warning; the side face has no pass, so its note stays.
    assert_eq!(finish_warnings(&done), ["surface finish Ra 0.8 on face 2 (+Z plane, 5731 mm²) and face 0 (−X plane, 600 mm²): not checked; face 2 is faced in the top setup with em6 (stated to leave Ra 0.8: held); no facing, flat or wall pass is planned on face 0"]);
    let checked: Vec<&Value> = done["decisions"].as_array().unwrap().iter().filter(|d| d["rule"].as_str().is_some_and(|r| r.starts_with("requirement.finish@"))).collect();
    assert_eq!(checked.len(), 1);
    assert_eq!(checked[0]["outcome"], "checked");
    assert_eq!(checked[0]["says"], "surface finish Ra 1.6 on the ⌀8 hole (face 9): held; the hole is bored with em6 (stated to leave Ra 0.8: held)");
    assert_eq!(checked[0]["features"], json!(["holes:9"]));
}

#[test]
fn a_tool_stated_rougher_does_not_hold_the_finish() {
    let plan = capp::plan::plan(&face_finishes(), None, &Default::default()).unwrap();
    let done = common::finished(&plan, &stating(common::example_tools(), &[("em6", 3.2)]));
    assert_eq!(finish_warnings(&done)[0], "surface finish Ra 1.6 on the ⌀8 hole (face 9): not held; the hole is bored with em6 (em6 is stated to leave Ra 3.2: not held)");
}

/// The analysis with no fit on any hole: only its finish can ask for a ream.
fn unfitted(mut v: Value) -> Value {
    match &mut v {
        Value::Object(m) => {
            if m.get("fit").is_some_and(|f| f.is_string()) { m.remove("fit"); }
            for (_, x) in m.iter_mut() { *x = unfitted(x.take()); }
        }
        Value::Array(a) => for x in a.iter_mut() { *x = unfitted(x.take()); },
        _ => {}
    }
    v
}

#[test]
fn a_finish_no_drill_holds_chooses_a_reamer_stated_to_hold_it() {
    let plan = capp::plan::plan(&unfitted(face_finishes()), None, &Default::default()).unwrap();
    // A ⌀7.8 drill for the pilot and an 8 mm reamer stated to leave Ra 0.4; em6 states Ra 3.2.
    let mut tools = stating(common::example_tools(), &[("em6", 3.2)]);
    let list = tools["tools"].as_array_mut().unwrap();
    let mut drill = list.iter().find(|t| t["id"] == "drill6.6").unwrap().clone();
    drill["id"] = json!("drill7.8");
    drill["diameter"] = json!(7.8);
    drill["number"] = json!(11);
    list.push(drill);
    let mut reamer = common::example_reamer(8., "H7", 7.8);
    reamer["finish_ra_um"] = json!(0.4);
    list.push(reamer);
    let done = common::finished(&plan, &tools);
    let ops = done["setups"][0]["operations"].as_array().unwrap();
    let ream = ops.iter().find(|o| o["kind"] == "ream").expect("the hole is reamed");
    assert_eq!((&ream["features"], &ream["tool"]), (&json!(["holes:9"]), &json!("reamer8h7")), "{ream:#}");
    let drilled = ops.iter().find(|o| o["kind"] == "holes" && o["features"] == json!(["holes:9"])).unwrap();
    assert_eq!(drilled["tool"], "drill7.8");
    let why = done["decisions"].as_array().unwrap().iter().find(|d| d["rule"].as_str().is_some_and(|r| r.starts_with("process.ream_for_finish@"))).unwrap();
    assert_eq!(why["says"], "the ⌀8 hole in the top setup is reamed with reamer8h7, stated to leave Ra 0.4, for the Ra 1.6 its faces need: em6, which would cut it, is stated to leave Ra 3.2; it is drilled to its pilot first");
    // Reamed, the finish is held: no longer a warning.
    assert!(finish_warnings(&done).iter().all(|w| !w.starts_with("surface finish Ra 1.6")), "{:#?}", finish_warnings(&done));
    valid(&done);
    // Finishing again adds no second ream.
    let again = common::finished(&done, &tools);
    assert_eq!(again["setups"][0]["operations"].as_array().unwrap().iter().filter(|o| o["kind"] == "ream").count(), 1);
}

fn valid(plan: &Value) {
    let schema: Value = serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../schemas/plan-1.schema.json")).unwrap()).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let errors: Vec<String> = validator.iter_errors(plan).map(|e| format!("{e} at {}", e.instance_path())).take(5).collect();
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

fn checks(plan: &Value) -> Vec<&Value> {
    plan["decisions"].as_array().unwrap().iter().filter(|d| d["rule"].as_str().is_some_and(|r| r.starts_with("requirement.finish@")) && d.get("superseded_by").is_none()).collect()
}

#[test]
fn a_held_finish_is_judged_again_when_the_plan_is_finished_again() {
    let plan = capp::plan::plan(&face_finishes(), None, &Default::default()).unwrap();
    let held = common::finished(&plan, &stating(common::example_tools(), &[("em6", 0.8)]));
    valid(&held);
    assert_eq!(checks(&held).len(), 1);
    // The shop now states em6 rougher: the warning is back and the check is no longer live.
    let rougher = common::finished(&held, &stating(common::example_tools(), &[("em6", 3.2)]));
    assert!(finish_warnings(&rougher).contains(&"surface finish Ra 1.6 on the ⌀8 hole (face 9): not held; the hole is bored with em6 (em6 is stated to leave Ra 3.2: not held)".to_string()), "{:#?}", finish_warnings(&rougher));
    assert!(checks(&rougher).is_empty());
    valid(&rougher);
    // And held once more: one live check, no warning.
    let again = common::finished(&rougher, &stating(common::example_tools(), &[("em6", 0.4)]));
    assert!(finish_warnings(&again).iter().all(|w| !w.starts_with("surface finish Ra 1.6")));
    assert_eq!(checks(&again).len(), 1);
    assert!(checks(&again)[0]["says"].as_str().unwrap().contains("stated to leave Ra 0.4: held"));
}

/// The plate with a finish on one of its six ⌀6.6 holes (face 6), a ⌀6.4 pilot drill and a
/// ⌀6.6 reamer stated to leave Ra 0.4.
fn one_of_six(flutes: f64) -> (Value, Value) {
    let mut analysis = fixture("plate.analysis.json");
    analysis["existing"].as_array_mut().unwrap().push(json!({"kind": "note", "type": "surface finish", "faces": [6], "number": 101, "finish": "Ra 1.6"}));
    let mut tools = stating(common::example_tools(), &[("drill6.6", 6.3)]);
    let list = tools["tools"].as_array_mut().unwrap();
    let mut drill = list.iter().find(|t| t["id"] == "drill6.6").unwrap().clone();
    drill["id"] = json!("drill6.4");
    drill["diameter"] = json!(6.4);
    drill["number"] = json!(11);
    list.push(drill);
    let mut reamer = common::example_reamer(6.6, "H7", 6.4);
    reamer["finish_ra_um"] = json!(0.4);
    reamer["flute_length"] = json!(flutes);
    list.push(reamer);
    (unfitted(analysis), tools)
}

#[test]
fn only_the_holes_a_finish_names_are_reamed() {
    let (analysis, tools) = one_of_six(30.);
    let plan = capp::plan::plan(&analysis, None, &Default::default()).unwrap();
    let done = common::finished(&plan, &tools);
    let ops = done["setups"][0]["operations"].as_array().unwrap();
    let reams: Vec<&Value> = ops.iter().filter(|o| o["kind"] == "ream").collect();
    assert_eq!(reams.len(), 1);
    assert_eq!(reams[0]["features"], json!(["holes:6"]));
    let at = |id: &str| ops.iter().find(|o| o["kind"] == "holes" && o["features"].as_array().unwrap().contains(&json!(id))).unwrap();
    assert_eq!((&at("holes:6")["tool"], &at("holes:6")["features"]), (&json!("drill6.4"), &json!(["holes:6"])));
    assert_eq!(at("holes:7")["tool"], "drill6.6");
    assert_eq!(at("holes:7")["features"].as_array().unwrap().len(), 5);
    let why = done["decisions"].as_array().unwrap().iter().find(|d| d["rule"].as_str().is_some_and(|r| r.starts_with("process.ream_for_finish@"))).unwrap();
    assert!(why["says"].as_str().unwrap().starts_with("the ⌀6.6 hole in the top setup is reamed with reamer6.6h7, stated to leave Ra 0.4, for the Ra 1.6 its faces need: drill6.6, which would cut it, is stated to leave Ra 6.3"), "{}", why["says"]);
    valid(&done);
}

#[test]
fn a_reamer_too_short_for_the_hole_is_not_planned_and_no_fit_is_claimed() {
    let (analysis, tools) = one_of_six(3.);
    let plan = capp::plan::plan(&analysis, None, &Default::default()).unwrap();
    let done = common::finished(&plan, &tools);
    assert!(done["setups"][0]["operations"].as_array().unwrap().iter().all(|o| o["kind"] != "ream"));
    let warnings: Vec<&str> = done["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).collect();
    assert!(warnings.iter().all(|w| !w.starts_with("fit ")), "{warnings:#?}");
    assert!(warnings.iter().any(|w| w.starts_with("surface finish Ra 1.6 on the ⌀6.6 hole (face 6): not held; the hole is drilled with drill6.6 (drill6.6 is stated to leave Ra 6.3: not held)")), "{warnings:#?}");
}
