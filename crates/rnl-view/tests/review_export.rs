//! Offline review pictures use the full level for thread identity and status.
use rnl_runtime::source::MemoryProvider;
use rnl_view::review::{select, svg, svg_with, CommentStatus, Filter, ReviewDrawOptions};
use rnl_view::{build, BuildOptions, Document};

fn drawing(body: &str) -> Document {
    let text = format!("* test\nR1 a b 1k\n* @RNL {{ #R1 @PLACE(0,0) }}\n{body}\n.end\n");
    build("a.sp", &MemoryProvider::new().with("a.sp", &text), &BuildOptions::default()).unwrap()
}

fn picture(doc: &Document, filter: &Filter) -> String {
    let selected = select(doc, filter).unwrap();
    let s = &selected[0];
    svg(doc, s, s.level.svg.clone().unwrap(), false, false).unwrap()
}

#[test]
fn local_ids_win_and_sidecar_replies_set_status_before_layer_filtering() {
    let files = MemoryProvider::new()
        .with(
            "a.sp",
            r##"* a
R1 a b 1k
* @RNL { #R1 @PLACE(0,0) }
* @RNL(type="comment", id="source", layer="red", anchor="#R1", text="why") {}
.end
"##,
        )
        .with(
            "a.sp.comment.rnl",
            r#"* comments for a.sp
.include "a.sp"
* @RNL(type="header") { @VERSION("0.4") }
* @RNL(type="comment", id="answer", reply="source", layer="blue", text="yes") {}
* @RNL(type="comment", id="closed", reply="answer", status="resolved", text="done") {}
"#,
        );
    let mut doc = build("a.sp.comment.rnl", &files, &BuildOptions::default()).unwrap();
    let status = Some(CommentStatus::Resolved);
    let all = picture(&doc, &Filter { status, ..Default::default() });
    assert_eq!(all.matches("comment-badge resolved").count(), 1);
    assert!(all.contains("data-thread=\"source\"") && all.contains(">3</text>"));
    let hidden =
        picture(&doc, &Filter { status, hidden_layers: vec!["purple".into(), "blue".into()], ..Default::default() });
    assert!(hidden.contains(">1</text>") && hidden.contains("comment-badge resolved"));
    let open = Filter { status: Some(CommentStatus::Open), ..Default::default() };
    assert_eq!(picture(&doc, &open), doc.levels[0].svg.as_deref().unwrap());
    // A local ID takes precedence. An ambiguous reference from a third file stays an orphan.
    let comments = &mut doc.levels[0].comments;
    let answer = comments.iter().position(|c| c.id.as_deref() == Some("answer")).unwrap();
    let closed = comments.iter().position(|c| c.id.as_deref() == Some("closed")).unwrap();
    comments[answer].reply = None;
    comments[answer].id = Some("source".into());
    comments[closed].reply = Some("source".into());
    let count = |doc: &Document| select(doc, &Filter { status, ..Default::default() }).unwrap()[0].indices.len();
    assert_eq!(count(&doc), 2);
    doc.levels[0].comments[closed].file_index = None;
    assert_eq!(count(&doc), 1);
}

#[test]
fn exact_layer_names_coexist_with_palette_buckets_and_empty_selections() {
    let doc = drawing(
        r#"* @RNL(type="comment",id="plain1") { @LINE {(0,0) (1,2)} }
* @RNL(type="comment",id="custom",layer="bias-check") { @LINE {(0,0) (1,2)} }
* @RNL(type="comment",id="purple",layer="purple") { @LINE {(0,0) (1,2)} }"#,
    );
    for layer in ["default", "purple"] {
        let exact = picture(&doc, &Filter { layer: Some(layer.into()), ..Default::default() });
        assert_eq!(exact.matches("class=\"comment-badge\"").count(), 2);
        assert!(!exact.contains("custom"));
        let hidden = Filter { hidden_layers: vec![layer.into()], ..Default::default() };
        assert_eq!(picture(&doc, &hidden), doc.levels[0].svg.as_deref().unwrap());
        assert!(select(&doc, &Filter { id: Some("custom".into()), ..hidden }).is_err());
    }
    let custom = picture(&doc, &Filter { layer: Some("bias-check".into()), ..Default::default() });
    assert!(custom.contains("data-comment=\"custom\"") && custom.contains("data-layer=\"purple\""));
    let bad = serde_json::from_str::<Filter>(r#"{"status":"closed"}"#);
    assert!(bad.is_err());
    assert!(serde_json::from_str::<Filter>(r#"{"hidden_layer":[]}"#).is_err());
}

#[test]
fn badges_avoid_points_and_share_the_canvas_row_spacing() {
    let doc = drawing(
        r#"* @RNL(type="comment",id="point1") { (0,0) @CIRCLE(radius=0.5) }
* @RNL(type="comment",id="point2") { (0,0) @CIRCLE(radius=0.5) }"#,
    );
    let svg = picture(&doc, &Filter::default());
    for x in [-13, 13] {
        assert!(svg.contains(&format!("translate({x} -20)")), "{svg}");
    }
    assert!(!svg.contains("system-ui"));
    let svg = picture(&drawing(r#"* @RNL(type="comment",id="sketch") { @LINE {(-1,-1) (0,0)} }"#), &Filter::default());
    assert!(svg.contains("translate(10 -10)"));
}

#[test]
fn theming_preserves_the_overlay_palette_and_the_host_paper() {
    let doc = drawing(r#"* @RNL(type="comment",id="paint1") { (0,0) @CIRCLE(radius=0.5) }"#);
    let selected = select(&doc, &Filter::default()).unwrap();
    let base = r##"<svg><rect class="backdrop" fill="white"/><g class="usage-underlays"><rect fill="#000000"/></g><path stroke="#000000"/><g class="usage-overlays"><g><text fill="#000000"/></g></g><g class="current-overlays" stroke="#000000"></g></svg>"##;
    let draw = |paper: Option<&str>, recolor_base| {
        svg_with(
            &doc,
            &selected[0],
            base.into(),
            &ReviewDrawOptions { dark: true, crop: true, paper: paper.map(String::from), recolor_base },
        )
    };
    let themed = draw(None, true).unwrap();
    assert!(themed.contains("<path stroke=\"#e9ecef\""));
    assert_eq!(themed.matches("#000000").count(), 3);
    assert!(themed.find("usage-overlays").unwrap() < themed.find("comment-marks").unwrap());
    assert!(themed.find("comment-marks").unwrap() < themed.find("current-overlays").unwrap());
    assert!(draw(None, false).unwrap().contains("fill=\"white\""));
    for paper in ["#abc", "#18181c", "#aabbccff"] {
        let image = draw(Some(paper), false).unwrap();
        assert_eq!(image.matches("#000000").count(), 4);
        assert_eq!(image.matches(paper).count(), 2);
    }
    for paper in ["abc", "#0000", "#zzzzzz", "#fff\" onload=\"x"] {
        assert!(draw(Some(paper), false).is_err());
    }
}

#[test]
fn text_only_threads_use_pin_net_and_group_geometry() {
    let doc = drawing(
        r##"R2 b 0 1k
* @RNL { #R2 @PLACE(30,0); %core = {#R1 #R2} @GROUP; &b @WIRE {#R1:2 (9,6) #R2:1} }
* @RNL(type="comment",id="pintop",anchor="#R1:1",text="Pin") {}
* @RNL(type="comment",id="frames",anchor="%core",text="Group") {}
* @RNL(type="comment",id="nettop",anchor="&b",text="Net") {}"##,
    );
    let level = &doc.levels[0];
    let position = |id: &str| {
        let svg = picture(&doc, &Filter { id: Some(id.into()), ..Default::default() });
        let badge = svg.split_once("class=\"comment-badge\"").unwrap().1;
        let coords = badge.split_once("translate(").unwrap().1.split_once(')').unwrap().0;
        let mut pair = coords.split_whitespace().map(|v| v.parse::<f64>().unwrap());
        [pair.next().unwrap(), pair.next().unwrap()]
    };
    let [x, y] = level.comments.iter().find(|c| c.id.as_deref() == Some("pintop")).unwrap().origin.unwrap();
    assert_eq!(position("pintop"), [x * level.scale, -y * level.scale]);
    let [l, t, r, b] = level.usages.iter().find(|u| u.id == "%core").unwrap().frame.as_ref().unwrap().bounds;
    assert_eq!(position("frames"), [(l + r) / 2., (t + b) / 2.]);
    let [x, y] = position("nettop");
    assert!(level.hits.iter().filter(|h| h.kind == "wire").any(|h| h.points.windows(2).any(|w| {
        let [[a, b], [c, d]] = [w[0], w[1]];
        ((x - a) * (d - b) - (y - b) * (c - a)).abs() < 1e-6
            && x >= a.min(c)
            && x <= a.max(c)
            && y >= b.min(d)
            && y <= b.max(d)
    })));
}

#[test]
fn rotated_text_extends_the_crop_along_its_baseline() {
    let doc = drawing(
        r#"* @RNL(type="comment",id="rotate") { (10,10) @TEXT("A long description of this branch",size=2,rotate=90,valign="bottom") }"#,
    );
    let selected = select(&doc, &Filter::default()).unwrap();
    let s = &selected[0];
    let svg = svg(&doc, s, s.level.svg.clone().unwrap(), true, false).unwrap();
    let view = svg.split_once("viewBox=\"").unwrap().1.split_once('"').unwrap().0;
    let bounds: Vec<f64> = view.split_whitespace().map(|v| v.parse().unwrap()).collect();
    assert!(svg.contains("dominant-baseline=\"text-after-edge\""));
    assert!(bounds[1] < -30. * s.level.scale, "{view}");
}

#[test]
fn crop_follows_the_selected_reply_and_named_points_without_hits() {
    let doc = drawing(
        r##"R2 b c 2k
* @RNL { %p = (100,0); #R2 @PLACE(100,0) }
* @RNL(type="comment",id="thread",anchor="#R1",text="first") {}
* @RNL(type="comment",id="answer",reply="thread",anchor="#R2",text="here") {}
* @RNL(type="comment",id="pointx",anchor="%p",text="look") {}"##,
    );
    for id in ["answer", "pointx"] {
        let selected = select(&doc, &Filter { id: Some(id.into()), ..Default::default() }).unwrap();
        let s = &selected[0];
        let image = svg(&doc, s, s.level.svg.clone().unwrap(), true, false).unwrap();
        let view = image.split_once("viewBox=\"").unwrap().1.split_once('"').unwrap().0;
        let b: Vec<f64> = view.split_whitespace().map(|v| v.parse().unwrap()).collect();
        let x = 100. * s.level.scale;
        assert!(b[0] > 0. && b[0] < x && x < b[0] + b[2], "{id}: {view}");
        if id == "answer" {
            assert!(image.contains(r#"data-thread="thread""#));
        }
    }
}

#[test]
fn hiding_the_root_does_not_reorder_badges_at_the_same_anchor() {
    let doc = drawing(
        r##"* @RNL(type="comment",id="first1",anchor="#R1",layer="red",text="A") {}
* @RNL(type="comment",id="second",anchor="#R1",text="B") {}
* @RNL(type="comment",id="reply1",reply="first1",text="C") {}"##,
    );
    let hidden = picture(&doc, &Filter { hidden_layers: vec!["red".into()], ..Default::default() });
    assert!(hidden.find("first1").unwrap() < hidden.find("second").unwrap());
}

#[test]
fn decimal_collinear_arcs_are_segments_and_short_curves_have_no_arrowheads() {
    let mut doc = drawing(r#"* @RNL(type="comment",id="arc123") { @ARC(arrow="both") {(9.6,0) (14.6,1) (19.6,2)} }"#);
    assert_eq!(doc.levels[0].comments[0].bounds, Some([9.6, 0., 19.6, 2.]));
    let image = picture(&doc, &Filter::default());
    let path = image.split_once("data-comment=\"arc123\"").unwrap().1.split_once("/>").unwrap().0;
    assert!(path.contains(" L") && !path.contains(" A"), "{path}");
    for kind in ["BEZIER", "ARC"] {
        let mark = &mut doc.levels[0].comments[0].marks[0];
        mark.kind = kind;
        mark.points.pop();
        let image = picture(&doc, &Filter::default());
        assert!(!image.contains("class=\"head\""));
        assert!(!image
            .split_once("data-comment=\"arc123\"")
            .unwrap()
            .1
            .split_once("</g>")
            .unwrap()
            .0
            .contains("<path"));
    }
}
