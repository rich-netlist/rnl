//! The hint of a fact discarded in a conflict names every set of facts taken in that has no
//! solution with it and from which no fact can be left out (8.5), however many facts there are.
use rnl_runtime::{diag::codes, source::MemoryProvider, Options};
use rnl_solve::interpret_file;
use std::path::Path;

/// The hints of the facts discarded, by what was discarded: each with the number of sets it names
/// and whether it says its list is complete.
fn hints(devices: usize, body: &str) -> Vec<(String, usize, bool)> {
    let devices: String = (0..devices).map(|i| format!("R{i} a{i} 0 1k\n")).collect();
    let text =
        format!("* sets\n* @RNL(type=\"header\") {{ @VERSION(\"0.4\") }}\n{devices}* @RNL {{\n{body}* }}\n.end\n");
    let r = interpret_file(
        Path::new("main.sp"),
        None,
        &MemoryProvider::new().with("main.sp", &text),
        &Options { std: false, problems: true, ..Default::default() },
    )
    .unwrap();
    r.diagnostics()
        .iter()
        .filter(|d| d.code == codes::CONFLICT_FACT_DISCARDED_WITH_SETS)
        .map(|d| {
            let what = d.message.split(" is discarded").next().unwrap().to_string();
            (what, d.message.matches(", nor with ").count() + 1, !d.message.contains("may not be complete"))
        })
        .collect()
}

fn members(range: std::ops::Range<usize>) -> String {
    range.map(|i| format!("#R{i}")).collect::<Vec<_>>().join(" ")
}

#[test]
fn align_names_every_pair_of_placements_apart() {
    for m in [16, 17, 40] {
        let places: String =
            (0..m).map(|i| format!("*   #R{i} @PLACE(x={}, y={}, priority=\"high\");\n", 4 * i, 8 * i)).collect();
        let found = hints(m, &format!("{places}*   {{{}}} @ALIGN(\"y\")\n", members(0..m)));
        assert_eq!(found, [("ALIGN".to_string(), m * (m - 1) / 2, true)], "m = {m}");
    }
}

#[test]
fn order_names_every_pair_out_of_order() {
    for m in [16, 17, 40] {
        let places: String =
            (0..m).map(|i| format!("*   #R{i} @PLACE(x={}, y=0, priority=\"high\");\n", 4 * (m - i))).collect();
        let found = hints(m, &format!("{places}*   {{{}}} @ORDER(\"left-to-right\")\n", members(0..m)));
        assert_eq!(found, [("ORDER".to_string(), m * (m - 1) / 2, true)], "m = {m}");
    }
}

#[test]
fn distribute_names_every_three_members_with_unequal_steps() {
    // every member a step of 4 from the one before, but the last, which is 2 further: any two of
    // the others with the last are uneven, and any members of the others even
    for m in [16, 17, 40] {
        let places: String = (0..m)
            .map(|i| {
                let x = 4 * i + if i == m - 1 { 2 } else { 0 };
                format!("*   #R{i} @PLACE(x={x}, y=0, priority=\"high\");\n")
            })
            .collect();
        let found = hints(m, &format!("{places}*   {{{}}} @DISTRIBUTE(\"left-to-right\")\n", members(0..m)));
        assert_eq!(found, [("DISTRIBUTE".to_string(), (m - 1) * (m - 2) / 2, true)], "m = {m}");
    }
}

#[test]
fn distance_of_two_sets_names_the_two_placements_of_each_pair() {
    // a set in a slot stands for each member (14.1): sides of 9 members make 81 DISTANCEs, each
    // between one member of each side, and each in conflict with the placements of its two
    // members, whether they are too close or too far apart
    let k = 9;
    for (x, limit) in [(2, "min=10"), (40, "max=10")] {
        let places: String = (0..2 * k)
            .map(|i| format!("*   #R{i} @PLACE(x={}, y={i}, priority=\"high\");\n", if i < k { 0 } else { x }))
            .collect();
        let body = format!(
            "{places}*   {{{}}} {{{}}} @DISTANCE(\"left-to-right\", {limit})\n",
            members(0..k),
            members(k..2 * k)
        );
        assert_eq!(hints(2 * k, &body), vec![("DISTANCE".to_string(), 1, true); k * k], "{limit}");
    }
}

#[test]
fn a_list_of_orientations_names_each_list_and_each_two_lists_that_leave_it_out() {
    // R90 against lists that each leave it out: one list a set
    let lists: String = (0..17).map(|_| "*   #R0 @ORIENT([\"R0\",\"MY\"], priority=\"high\");\n").collect();
    let found = hints(1, &format!("*   #R0 @ORIENT(\"R90\");\n{lists}"));
    assert_eq!(found, [("the orientation R90 of #R0".to_string(), 17, true)]);
    // [MY, R90] against nine lists that leave out R90 and nine that leave out MY: one of each a set
    let lists: String = (0..9)
        .map(|_| "*   #R0 @ORIENT([\"R0\",\"MY\"], priority=\"high\");\n*   #R0 @ORIENT([\"R0\",\"R90\"], priority=\"high\");\n")
        .collect();
    let found = hints(1, &format!("*   #R0 @ORIENT([\"MY\",\"R90\"]);\n{lists}"));
    assert_eq!(found, [("the orientation [MY, R90] of #R0".to_string(), 81, true)]);
}
