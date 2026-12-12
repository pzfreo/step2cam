//! Spindle speed and feed calculated from the cutting speed and feed the shop states for a tool
//! (tool.cutting_data.calculated), and the spindle power a pass needs (machine.spindle.power).
mod common;
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

fn read(path: &str) -> Value {
    serde_json::from_str(&fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..").join(path)).unwrap()).unwrap()
}

/// The plate, in aluminium.
fn plate() -> Value {
    let mut analysis = read("tests/fixtures/plate.analysis.json");
    analysis["table"] = json!({"rows": []});
    analysis["resume"] = json!({"answers": {"part.material": "Aluminium 6082-T6"}});
    analysis
}

/// The example library, with the 6 mm end mill's data for group N replaced.
fn library(em6_n: Value) -> Value {
    let mut library = read("examples/tools.example.json");
    for tool in library["tools"].as_array_mut().unwrap() {
        if tool["id"] == "em6" {
            tool["flutes"] = json!(3);
            tool["cutting_data"] = json!({"N": em6_n});
        }
    }
    library
}

fn finished(library: &Value) -> Value {
    let mut plan = capp::plan::plan(&plate(), Some(&read("tests/fixtures/plate.mesh.json")), &Default::default()).unwrap();
    capp::finish(&mut plan, library, &[]).unwrap();
    plan
}

fn facing(plan: &Value) -> &Value {
    plan["setups"][0]["operations"].as_array().unwrap().iter().find(|o| o["kind"] == "facing" && o["tool"] == "em6").expect("em6 faces the top")
}

fn said<'a>(plan: &'a Value, op: &Value, rule: &str) -> Vec<&'a str> {
    let because: Vec<&Value> = op["because"].as_array().unwrap().iter().collect();
    plan["decisions"].as_array().unwrap().iter()
        .filter(|d| because.contains(&&d["id"]) && d["rule"].as_str().unwrap().starts_with(rule))
        .filter_map(|d| d["says"].as_str()).collect()
}

#[test]
fn speed_and_feed_are_calculated_from_the_cutting_speed_and_feed_per_tooth() {
    let plan = finished(&library(json!({"cutting_speed_m_min": 150, "feed_per_tooth_mm": 0.04})));
    let op = facing(&plan);
    // n = 1000 × 150/(π × 6) = 7958 rpm; vf = 0.04 × 3 × 7958 = 955, at the stated feed per
    // tooth: no allowance for chip thinning at facing's lighter stepover.
    assert_eq!(op["technology"]["spindle_rpm"], 7958.0);
    assert_eq!(op["technology"]["feed_mm_min"], 955.0);
    assert_eq!(op["technology"]["calculated"], json!(["spindle_rpm", "feed_mm_min"]));
    assert_eq!(op["technology"]["source"], "cutting_data.N");
    assert_eq!(said(&plan, op, "tool.cutting_data.calculated@"), [
        "em6: spindle speed n = 1000·vc/(π·D) = 1000 × 150/(π × 6) = 7958 rpm",
        "em6: feed vf = fz·z·n = 0.04 × 3 × 7958 = 955 mm/min",
        "em6: its stated plunge is for 10000 rpm, so it is scaled by 7958/10000 = 0.7958 for the calculated speed",
    ]);
    assert_eq!(op["technology"]["plunge_mm_min"], 119.37);
    let validator = jsonschema::validator_for(&read("schemas/plan-1.schema.json")).unwrap();
    assert!(validator.is_valid(&plan), "{:?}", validator.iter_errors(&plan).map(|e| e.to_string()).collect::<Vec<_>>());
    // And the G-code runs at them.
    let (jobs, _) = step2cam::job::jobs(&plan, &library(json!({"cutting_speed_m_min": 150, "feed_per_tooth_mm": 0.04}))).unwrap();
    let face = jobs[0].manifest["operations"].as_array().unwrap().iter().find(|o| o["kind"] == "facing").unwrap();
    assert_eq!(face["spindle_rpm"], 7958.0);
    assert_eq!(face["feed_mm_min"], 955.0);
    // The ⌀8 hole em6 bores helically: the feed is at the edge, so the centre is fed at
    // 955 × (8 − 6)/8 = 239 mm/min.
    let bore = plan["setups"][0]["operations"].as_array().unwrap().iter().find(|o| o["kind"] == "holes" && o["tool"] == "em6").expect("em6 bores the ⌀8 hole");
    assert_eq!(bore["technology"]["feed_mm_min"], 239.0);
    assert!(said(&plan, bore, "tool.cutting_data.calculated@").contains(&"em6: feed vf = fz·z·n = 0.04 × 3 × 7958 = 955 mm/min at the edge; at the tool's centre on the ⌀8 hole, × (8 − 6)/8 = 239 mm/min"));
}

#[test]
fn a_thread_mill_is_fed_at_its_centre() {
    let mut library = library(json!({}));
    for tool in library["tools"].as_array_mut().unwrap() {
        if tool["id"] == "tm3" {
            tool["flutes"] = json!(3);
            tool["cutting_data"] = json!({"N": {"cutting_speed_m_min": 75, "feed_per_tooth_mm": 0.02}});
        }
    }
    let mut analysis = plate();
    analysis["resume"]["answers"]["hole.function:holes:12"] = json!("tapped:M5");
    let mut plan = capp::plan::plan(&analysis, None, &Default::default()).unwrap();
    capp::finish(&mut plan, &library, &[]).unwrap();
    let op = plan["setups"].as_array().unwrap().iter().flat_map(|s| s["operations"].as_array().unwrap()).find(|o| o["kind"] == "thread").unwrap();
    // n = 75000/(π × 3) = 7958; at the edge 0.02 × 3 × 7958 = 477; the centre circles the M5's
    // major diameter, so × (5 − 3)/5 = 191.
    assert_eq!(op["technology"]["spindle_rpm"], 7958.0);
    assert_eq!(op["technology"]["feed_mm_min"], 191.0);
    assert!(said(&plan, op, "tool.cutting_data.calculated@").contains(&"tm3: feed vf = fz·z·n = 0.02 × 3 × 7958 = 477 mm/min at the edge; at the tool's centre on the ⌀5 thread's major diameter, × (5 − 3)/5 = 191 mm/min"));
}

#[test]
fn with_only_a_cutting_speed_the_stated_feeds_scale_with_the_speed() {
    // em6 states 10000 rpm, 600 mm/min feed and 150 plunge; 150 m/min gives 7958 rpm.
    let plan = finished(&library(json!({"cutting_speed_m_min": 150})));
    let op = facing(&plan);
    assert_eq!(op["technology"]["spindle_rpm"], 7958.0);
    assert_eq!(op["technology"]["feed_mm_min"], 477.48);
    assert_eq!(op["technology"]["plunge_mm_min"], 119.37);
    assert_eq!(op["technology"]["calculated"], json!(["spindle_rpm"]));
    assert!(said(&plan, op, "tool.cutting_data.calculated@").contains(&"em6: its stated feed and plunge are for 10000 rpm, so they are scaled by 7958/10000 = 0.7958 for the calculated speed"), "{:?}", said(&plan, op, "tool.cutting_data.calculated@"));
}

#[test]
fn a_tap_s_speed_is_calculated_and_its_feed_stays_pitch_times_rpm() {
    let mut tools = common::example_tools();
    let mut tap = common::example_tap(5., 0.8, 2.);
    tap["cutting_data"] = json!({"N": {"cutting_speed_m_min": 20}});
    tools["tools"].as_array_mut().unwrap().push(tap.clone());
    tools["overrides"]["material"] = json!("6082-T6");
    let plan = common::finished(&capp::plan::plan(&common::fixture("plate-m5.analysis.json"), None, &Default::default()).unwrap(), &tools);
    let op = plan["setups"].as_array().unwrap().iter().flat_map(|s| s["operations"].as_array().unwrap()).find(|o| o["kind"] == "thread").unwrap();
    // n = 20000/(π × 5) = 1273.
    assert_eq!(op["tool"], "tap");
    assert_eq!(op["technology"]["spindle_rpm"], 1273.0);
    assert!(op["technology"].get("feed_mm_min").is_none());
    assert_eq!(said(&plan, op, "tool.cutting_data.calculated@"), ["tap: spindle speed n = 1000·vc/(π·D) = 1000 × 20/(π × 5) = 1273 rpm"]);
    // A feed per tooth or per rev on a tap is refused: its feed is pitch × rpm.
    for key in ["feed_per_tooth_mm", "feed_per_rev_mm"] {
        let mut tools = common::example_tools();
        let mut tap = tap.clone();
        tap["cutting_data"]["N"][key] = json!(0.1);
        tools["tools"].as_array_mut().unwrap().push(tap);
        let mut plan = capp::plan::plan(&common::fixture("plate-m5.analysis.json"), None, &Default::default()).unwrap();
        let err = capp::finish(&mut plan, &tools, &[]).unwrap_err();
        assert!(err.to_string().contains("tap feed is derived from pitch × rpm"), "{err}");
    }
}

#[test]
fn a_speed_or_feed_stated_outright_is_used_and_that_is_said() {
    let plan = finished(&library(json!({"cutting_speed_m_min": 150, "spindle_rpm": 9000, "feed_per_tooth_mm": 0.04, "feed_mm_min": 800})));
    let op = facing(&plan);
    assert_eq!(op["technology"]["spindle_rpm"], 9000);
    assert_eq!(op["technology"]["feed_mm_min"], 800);
    assert!(op["technology"].get("calculated").is_none());
    assert_eq!(said(&plan, op, "tool.cutting_data.calculated@"), [
        "em6: its stated 9000 rpm is used, not the 7958 rpm its cutting speed of 150 m/min gives",
        "em6: its stated feed 800 mm/min is used, not one calculated from its feed per tooth 0.04 mm",
    ]);
}

#[test]
fn without_flutes_the_feed_per_tooth_is_not_used() {
    let mut library = library(json!({"cutting_speed_m_min": 150, "feed_per_tooth_mm": 0.04}));
    for tool in library["tools"].as_array_mut().unwrap() {
        if tool["id"] == "em6" { tool.as_object_mut().unwrap().remove("flutes"); }
    }
    let plan = finished(&library);
    let op = facing(&plan);
    assert_eq!(op["technology"]["spindle_rpm"], 7958.0);
    assert_eq!(op["technology"]["feed_mm_min"], 477.48, "the tool's own feed, scaled with the calculated speed");
    assert!(said(&plan, op, "tool.cutting_data.calculated@").contains(&"em6: its feed per tooth is not used: the tool states no flutes"));
}

#[test]
fn a_calculated_speed_over_the_spindle_s_top_is_capped_with_the_feed() {
    // 1000 m/min on ⌀6 is 53052 rpm; the example spindle tops out at 24000.
    let plan = finished(&library(json!({"cutting_speed_m_min": 1000, "feed_per_tooth_mm": 0.04})));
    let op = facing(&plan);
    assert_eq!(op["technology"]["spindle_rpm"], 24000.0);
    assert_eq!(op["technology"]["capped"], true);
    let uncapped = (0.04f64 * 3. * 53052.).round();
    let feed = op["technology"]["feed_mm_min"].as_f64().unwrap();
    assert!((feed - uncapped * 24000. / 53052.).abs() < 1., "{feed}");
}

#[test]
fn a_drill_s_feed_is_calculated_from_its_feed_per_rev() {
    let mut library = library(json!({}));
    for tool in library["tools"].as_array_mut().unwrap() {
        if tool["id"] == "drill6.6" {
            tool["cutting_data"] = json!({"N": {"cutting_speed_m_min": 60, "feed_per_rev_mm": 0.12}});
        }
    }
    let plan = finished(&library);
    let op = plan["setups"][0]["operations"].as_array().unwrap().iter().find(|o| o["tool"] == "drill6.6").unwrap();
    // n = 60000/(π × 6.6) = 2894 rpm; vf = 0.12 × 2894 = 347.
    assert_eq!(op["technology"]["spindle_rpm"], 2894.0);
    assert_eq!(op["technology"]["feed_mm_min"], 347.0);
}

#[test]
fn a_pass_that_needs_more_than_the_spindle_s_power_is_warned_of() {
    let mut library = library(json!({}));
    library["machines"][0]["spindle"]["power_kw"] = json!(0.05);
    let plan = finished(&library);
    let warned: Vec<&str> = plan["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).filter(|w| w.contains("more than the spindle's")).collect();
    assert!(!warned.is_empty(), "{:#?}", plan["warnings"]);
    assert!(warned.iter().any(|w| w.starts_with("setup top: facing pass with em6: about ") && w.contains("is more than the spindle's 0.05 kW; at most")), "{warned:#?}");
    // A material with no force reference is not checked.
    let mut analysis = plate();
    analysis["resume"] = json!({"answers": {"part.material": "PA66"}});
    let mut p = capp::plan::plan(&analysis, Some(&read("tests/fixtures/plate.mesh.json")), &Default::default()).unwrap();
    capp::finish(&mut p, &library, &[]).unwrap();
    assert!(!p["warnings"].as_array().unwrap().iter().filter_map(Value::as_str).any(|w| w.contains("more than the spindle's")));
}
