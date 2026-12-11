//! The part's material: the stock material the user states, the resources' override or the
//! part's PMI, its ISO 513 group, and the
//! cutting data a tool states for that group.
use capp::reference::iso513_group;
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

fn read(path: &str) -> Value {
    serde_json::from_str(&fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(path)).unwrap()).unwrap()
}

/// Names as specify-pmi offers them (its src/materials.rs), with the group each belongs in.
#[test]
fn specify_cores_materials_fall_in_their_groups() {
    let group = |m: &str| iso513_group(m).map(|(g, _)| g);
    let cases: &[(&str, Option<&str>)] = &[
        ("Aluminium 6082-T6", Some("N")), ("Aluminium MIC-6 cast plate", Some("N")),
        ("Stainless steel 303 (1.4305)", Some("M")), ("Stainless steel 17-4PH (1.4542)", Some("M")),
        ("Steel 4140 (42CrMo4)", Some("P")), ("Silver steel (115CrV3)", Some("P")), ("Tool steel D2 (1.2379)", Some("P")),
        ("Brass CZ121 (CW614N)", Some("N")), ("Aluminium bronze CA104 (CW307G)", Some("N")), ("Beryllium copper C17200 (CW101C)", Some("N")),
        ("Titanium grade 5 Ti-6Al-4V (3.7165)", Some("S")), ("Inconel 718 (2.4668)", Some("S")), ("Monel 400 (2.4360)", Some("S")), ("Hastelloy C-276 (2.4819)", Some("S")),
        ("Cast iron EN-GJL-250", Some("K")), ("Ductile iron EN-GJS-500-7", Some("K")),
        ("Magnesium AZ31B", Some("N")), ("Zinc alloy Zamak 3", Some("N")),
        ("POM-C acetal copolymer", Some("N")), ("PA66 30% glass-filled", Some("N")), ("PEEK", Some("N")), ("PVC rigid", Some("N")), ("PET", Some("N")),
        ("PPSU", Some("N")), ("Garolite G-10 / FR-4", Some("N")), ("Tufnol Whale (paper phenolic)", Some("N")), ("Polyimide (Vespel)", Some("N")),
        ("UHMW-PE", Some("N")), ("PP polypropylene", Some("N")), ("PTFE, glass-filled (Rulon)", Some("N")),
        // Printed: not cut from stock as these groups mean.
        ("PLA (FDM)", None), ("ABS (FDM)", None), ("PA12 (MJF)", None), ("Tough resin (SLA)", None),
        ("Stainless steel 316L (DMLS)", None), ("Titanium Ti-6Al-4V (DMLS)", None), ("Maraging steel MS1 (DMLS)", None),
        // Nothing places it; and whole words only.
        ("Tungsten heavy alloy", None), ("Unobtainium", None), ("Competition grade", None),
    ];
    for (name, want) in cases {
        assert_eq!(group(name).as_deref(), *want, "{name}");
    }
}

fn plate(material: Option<&str>) -> Value {
    let mut analysis = read("tests/fixtures/plate.analysis.json");
    // The fixture states a material (Aluminium 6082-T6), in its PMI table as well as its answers;
    // these tests choose their own, or none.
    analysis["table"] = json!({"rows": []});
    analysis["resume"] = match material {
        Some(m) => json!({"answers": {"part.material": m}}),
        None => json!({"answers": {}}),
    };
    analysis
}

/// The end mill states its cutting data for aluminium; the drills do not.
fn library() -> Value {
    let mut library = read("examples/tools.example.json");
    for tool in library["tools"].as_array_mut().unwrap() {
        if tool["type"] == "end_mill" {
            tool["cutting_data"] = json!({"N": {"feed_mm_min": 1500, "spindle_rpm": 12000}});
        }
    }
    library
}

fn finished(analysis: &Value, library: &Value) -> Value {
    let mut plan = capp::plan::plan(analysis, Some(&read("tests/fixtures/plate.mesh.json")), &Default::default()).unwrap();
    capp::finish(&mut plan, library, &[]).unwrap();
    plan
}

#[test]
fn a_tool_cuts_aluminium_with_its_aluminium_data() {
    let plan = finished(&plate(Some("Aluminium 6082-T6")), &library());
    assert_eq!(plan["material"]["iso513"], "N");
    let ops = plan["setups"][0]["operations"].as_array().unwrap();
    let rough = ops.iter().find(|o| o["kind"] == "roughing").unwrap();
    assert_eq!(rough["technology"]["source"], "cutting_data.N");
    assert_eq!(rough["technology"]["feed_mm_min"], 1500);
    assert_eq!(rough["technology"]["stepdown_mm"], library()["tools"].as_array().unwrap().iter().find(|t| t["id"] == rough["tool"]).unwrap()["stepdown_mm"], "what the group does not state stays the tool's");
    let drilled = ops.iter().find(|o| o["kind"] == "holes" && o["iso14649"]["operation"] == "drilling").unwrap();
    assert_eq!(drilled["technology"]["source"], "tool");
    // And the G-code says so.
    let (jobs, _) = step2cam::job::jobs(&plan, &library()).unwrap();
    let manifest_rough = jobs[0].manifest["operations"].as_array().unwrap().iter().find(|o| o["kind"] == "roughing").unwrap();
    assert_eq!(manifest_rough["feed_mm_min"], 1500.0);
    assert_eq!(manifest_rough["spindle_rpm"], 12000.0);
}

#[test]
fn the_resources_can_override_the_material() {
    let mut library = library();
    library["overrides"] = json!({"material": "Steel EN8"});
    let plan = finished(&plate(Some("Aluminium 6082-T6")), &library);
    assert_eq!(plan["material"]["used"], "Steel EN8");
    assert_eq!(plan["material"]["iso513"], "P");
    let rough = plan["setups"][0]["operations"].as_array().unwrap().iter().find(|o| o["kind"] == "roughing").unwrap();
    assert_eq!(rough["technology"]["source"], "tool", "no data for P: the tool's own");
    let said = plan["decisions"].as_array().unwrap().iter().find(|d| d["rule"] == "requirement.material.group@2").unwrap();
    assert!(said["says"].as_str().unwrap().contains("override"), "{said}");
}

#[test]
fn with_no_material_the_tools_own_data_are_used() {
    let plan = finished(&plate(None), &library());
    assert_eq!(plan["material"]["iso513"], Value::Null);
    let rough = plan["setups"][0]["operations"].as_array().unwrap().iter().find(|o| o["kind"] == "roughing").unwrap();
    assert_eq!(rough["technology"]["source"], "tool");
}

/// The stock material the user states, as a supplied decision.
fn stated(library: &Value, material: Value) -> Value {
    let mut library = library.clone();
    library["decisions"] = json!([{"rule": "requirement.material.group", "subject": "part", "choice": material, "source": "user", "reason": "the stock on the bench"}]);
    library
}

fn conflicts(plan: &Value) -> Vec<&str> {
    plan["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|w| w.starts_with("material conflict")).collect()
}

#[test]
fn the_stock_material_the_user_states_is_used_and_a_differing_pmi_is_warned_of() {
    let plan = finished(&plate(Some("PA6T")), &stated(&library(), json!("PA66")));
    assert_eq!(plan["material"], json!({"specified": "PA6T", "override": null, "input": "PA66", "used": "PA66", "source": "input", "iso513": "N"}));
    let said = plan["decisions"].as_array().unwrap().iter().find(|d| d["rule"] == "requirement.material.group@2").unwrap();
    assert_eq!(said["says"], "PA66, from the stock material input, is ISO 513 group N (by the word \"pa66\")");
    assert_eq!(said["source"], "user");
    assert_eq!(plan["supplied_decisions"][0]["accepted"], true);
    assert_eq!(conflicts(&plan), ["material conflict: PA66 is used, from the stock material input, but the part's PMI (part.material) says PA6T: check which is right; cutting data for ISO 513 group N are used, and the grip is not checked against the cut (no reference for it)"]);
    let validator = jsonschema::validator_for(&read("schemas/plan-1.schema.json")).unwrap();
    assert!(validator.is_valid(&plan), "{:?}", validator.iter_errors(&plan).map(|e| e.to_string()).collect::<Vec<_>>());
}

#[test]
fn every_source_that_disagrees_is_named_once() {
    let mut library = stated(&library(), json!("PA66"));
    library["overrides"] = json!({"material": "Aluminium 2024"});
    let plan = finished(&plate(Some("PA6T")), &library);
    assert_eq!(plan["material"]["source"], "input");
    assert_eq!(conflicts(&plan), ["material conflict: PA66 is used, from the stock material input, but the resources' override says Aluminium 2024 and the part's PMI (part.material) says PA6T: check which is right; cutting data for ISO 513 group N are used, and the grip is not checked against the cut (no reference for it)"]);
    // Finishing again does not repeat it.
    let mut again = plan.clone();
    capp::finish(&mut again, &library, &[]).unwrap();
    assert_eq!(conflicts(&again).len(), 1);
}

#[test]
fn an_override_that_differs_from_the_pmi_is_warned_of_too() {
    let mut library = library();
    library["overrides"] = json!({"material": "Steel EN8"});
    let plan = finished(&plate(Some("Aluminium 6082-T6")), &library);
    assert_eq!(plan["material"]["source"], "override");
    assert_eq!(conflicts(&plan), ["material conflict: Steel EN8 is used, from the resources' override, but the part's PMI (part.material) says Aluminium 6082-T6: check which is right; cutting data for ISO 513 group P are used, and the grip is not checked against the cut (no reference for it)"]);
}

#[test]
fn sources_that_agree_are_no_conflict() {
    let plan = finished(&plate(Some("pa66 ")), &stated(&library(), json!("PA66")));
    assert!(conflicts(&plan).is_empty());
    // With no PMI material, the stock input is simply used.
    let plan = finished(&plate(None), &stated(&library(), json!("PA66")));
    assert_eq!(plan["material"]["used"], "PA66");
    assert!(conflicts(&plan).is_empty());
}

#[test]
fn a_stock_material_that_is_not_a_name_is_refused() {
    let plan = finished(&plate(Some("PA6T")), &stated(&library(), json!(" ")));
    assert_eq!(plan["material"]["used"], "PA6T");
    assert_eq!(plan["material"]["source"], "pmi");
    assert_eq!(plan["supplied_decisions"][0]["accepted"], false);
    assert_eq!(plan["supplied_decisions"][0]["refusal_reason"], "the choice must be the material's name");
}

#[test]
fn the_conflict_says_what_follows_from_the_material() {
    // Aluminium: the grip is checked. A name in no group: the tools' own data.
    let plan = finished(&plate(Some("PA66")), &stated(&library(), json!("Aluminium 2024-T3")));
    assert!(conflicts(&plan)[0].ends_with("check which is right; cutting data for ISO 513 group N are used, and the grip is checked against the cut for it"), "{:?}", conflicts(&plan));
    let plan = finished(&plate(Some("PA66")), &stated(&library(), json!("Unobtainium")));
    assert!(conflicts(&plan)[0].ends_with("check which is right; the tools' own cutting data are used (it is in no ISO 513 group), and the grip is not checked against the cut (no reference for it)"), "{:?}", conflicts(&plan));
}

#[test]
fn finishing_again_replaces_the_material_decision() {
    let library = stated(&library(), json!("PA66"));
    let mut plan = finished(&plate(Some("PA6T")), &library);
    capp::finish(&mut plan, &library, &[]).unwrap();
    let current: Vec<&Value> = plan["decisions"].as_array().unwrap().iter().filter(|d| d["rule"] == "requirement.material.group@2" && d.get("superseded_by").is_none()).collect();
    assert_eq!(current.len(), 1);
    assert_eq!(current[0]["source"], "user");
}

#[test]
fn a_stock_material_for_an_operation_is_not_taken_as_the_part_s() {
    let mut library = library();
    library["decisions"] = json!([{"rule": "requirement.material.group", "subject": "part", "operation": "top-1-facing", "choice": "PA66", "source": "user", "reason": "misplaced"}]);
    let plan = finished(&plate(Some("PA6T")), &library);
    assert_eq!(plan["material"]["used"], "PA6T");
    assert_eq!(plan["supplied_decisions"][0]["accepted"], false);
}
