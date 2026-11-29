//! Issue #817: an export's `component` without a version is the component's latest, as Antora
//! reads a coordinate without one and as `adocfoundry-cli --component` does.

mod common;

use common::{copy_tree, fixture, Client};
use serde_json::json;

#[test]
fn an_export_component_without_a_version_is_the_latest() {
    let directory = tempfile::tempdir().unwrap();
    let root = adoc_engine::normalize_path(&directory.path().join("book"));
    copy_tree(&fixture("pdf/book"), &root);
    let mut client = Client::start(&root, true);
    for (tool, output) in [
        ("export_pdf", "guide.pdf"),
        ("export_docx", "guide.docx"),
        ("export_kindle", "guide.kfx"),
        ("export_epub", "guide.epub"),
        ("export_docbook", "guide.xml"),
    ] {
        let exported = client
            .call(tool, json!({ "component": "guide", "output": output }))
            .unwrap_or_else(|error| panic!("{tool}: {error}"));
        assert!(
            exported["sources"].as_array().is_some_and(|s| s.len() > 1)
                || exported["pages"].as_u64().is_some_and(|pages| pages > 1),
            "{tool}: {exported}"
        );
        assert!(root.join(output).is_file(), "{tool}");
    }
    client.stop();
}
