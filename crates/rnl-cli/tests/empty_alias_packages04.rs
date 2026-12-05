//! Empty alias packages keep their package kind; empty ordinary and inline packages remain usable.
use std::path::Path;

use rnl_runtime::diag::{codes, Severity};
use rnl_runtime::source::MemoryProvider;
use rnl_runtime::{Interpretation, Options};

fn package(version: &str, aliases: bool, content: bool) -> String {
    let aliases = if aliases { "@ALIAS(\"@locate\",\"@PLACE\")" } else { "" };
    let content = if content { "@RNL {}\n" } else { "" };
    format!("@RNL(type=\"header\") {{ @VERSION(\"{version}\"); @PACKAGE(name=\"empty\",version=\"1.0\"); {aliases} }}\n{content}")
}

fn read(version: &str, keyword: &str, package: &str, inline: bool) -> Interpretation {
    let reference = if inline {
        "@USE-PACKAGE(name=\"empty\") {}".into()
    } else {
        format!("@{keyword}(name=\"empty\",path=\"empty.rnl\")")
    };
    let source =
        format!("* alias boundary\n* @RNL(type=\"header\") {{ @VERSION(\"{version}\"); {reference} }}\nR1 a b 1k\n");
    let files = MemoryProvider::new().with("main.sp", &source).with("empty.rnl", package);
    rnl_solve::interpret_file(Path::new("main.sp"), None, &files, &Options { std: false, ..Default::default() })
        .unwrap()
}

#[test]
fn an_alias_package_does_not_need_an_alias_to_have_its_kind() {
    for aliases in [false, true] {
        let package = package("0.4", aliases, false);
        let result = read("0.4", "USE-PACKAGE", &package, false);
        let errors: Vec<_> = result.diagnostics().into_iter().filter(|d| d.severity == Severity::Error).collect();
        assert_eq!(errors.len(), 1, "{:?}", result.diagnostics());
        assert_eq!(errors[0].code, codes::USE_PACKAGE_ALIAS_PACKAGE);
        assert_eq!(errors[0].loc.as_ref().unwrap().line, 2);
        let result = read("0.4", "USE-ALIASES", &package, false);
        assert!(!result.diagnostics().iter().any(|d| d.severity == Severity::Error), "{:?}", result.diagnostics());
    }
}

#[test]
fn empty_ordinary_records_and_inline_packages_keep_their_meaning() {
    for inline in [false, true] {
        let result = read("0.4", "USE-PACKAGE", &package("0.4", false, true), inline);
        assert!(!result.diagnostics().iter().any(|d| d.severity == Severity::Error), "{:?}", result.diagnostics());
    }
}
