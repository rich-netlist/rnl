//! Report when the core has read its first source, without changing file lookup or parsing.
use std::cell::Cell;

use rnl_runtime::source::Provider;
use tauri::{Emitter, WebviewWindow};

pub struct LoadingProvider<'a> {
    inner: &'a dyn Provider,
    window: &'a WebviewWindow,
    request_id: Option<&'a str>,
    parsing: Cell<bool>,
}

impl<'a> LoadingProvider<'a> {
    pub fn new(inner: &'a dyn Provider, window: &'a WebviewWindow, request_id: Option<&'a str>) -> Self {
        Self { inner, window, request_id, parsing: Cell::new(false) }
    }
}

impl Provider for LoadingProvider<'_> {
    fn path_key(&self, path: &str) -> String {
        self.inner.path_key(path)
    }
    fn auto_include(&self) -> Option<&dyn rnl_runtime::source::LibraryLookup> {
        self.inner.auto_include()
    }
    fn read(&self, path: &str) -> Option<String> {
        let text = self.inner.read(path);
        if text.is_none() || self.parsing.replace(true) {
            return text;
        }
        if let Some(id) = self.request_id {
            let _ = self.window.emit("load-stage", serde_json::json!({ "id": id, "stage": "parsing" }));
        }
        text
    }
    fn too_large(&self, path: &str) -> bool {
        self.inner.too_large(path)
    }

    fn package_files(&self) -> Vec<String> {
        self.inner.package_files()
    }

    fn package_candidates(&self, name: &str) -> Vec<String> {
        self.inner.package_candidates(name)
    }

    fn include_candidates(&self, name: &str) -> Vec<String> {
        self.inner.include_candidates(name)
    }

    fn base_dir(&self, from: &str) -> Option<String> {
        self.inner.base_dir(from)
    }
    fn registers_package(&self, path: &str) -> bool {
        self.inner.registers_package(path)
    }
    fn allows_reference(&self, from: &str, to: &str) -> bool {
        self.inner.allows_reference(from, to)
    }
    fn relative_path(&self, from: &str, base: &str, target: &str) -> Option<String> {
        self.inner.relative_path(from, base, target)
    }

    fn redirect_include(
        &self,
        from: &str,
        target: &str,
        section: Option<&str>,
    ) -> Option<rnl_runtime::source::RedirectedInclude> {
        self.inner.redirect_include(from, target, section)
    }

    fn include_candidates_from(&self, from: &str, name: &str) -> Vec<String> {
        self.inner.include_candidates_from(from, name)
    }

    fn redirect_package(&self, from: &str, name: &str, version: Option<&str>) -> Option<String> {
        self.inner.redirect_package(from, name, version)
    }

    fn package_candidates_from(&self, from: &str, name: &str) -> Vec<String> {
        self.inner.package_candidates_from(from, name)
    }
}
